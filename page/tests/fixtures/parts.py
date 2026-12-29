# /// script
# requires-python = ">=3.10"
# dependencies = ["playwright==1.66.1"]
# ///
"""Writes parts.json: pages that ask for more than one person's details, or seem to, as a real
browser gives them: the page's text and what the probe reads of each field.

    uv run page/tests/fixtures/parts.py [BROWSER [PROGRAM]]

BROWSER is `chromium` (which writes the file), `firefox` or `webkit` (which check that theirs says
the same of every title). It needs Playwright and that browser. The pages are made up here, with
nobody's details in them, and are never served: nothing goes out. `tests/parts.rs` holds which fields
are filled on each. Never edit the file by hand.

A field's `name` is the vault's key the model gives it (`when` for a birth date, where its own key would
say in the markup what it is for), and what follows a `/` tells two apart. A
name that begins with `+` is one that has to be filled; the others have to stay empty.
"""

import json
import re
import sys
from pathlib import Path

from playwright.sync_api import sync_playwright

PROBE = (Path(__file__).resolve().parents[2] / "src" / "probe.js").read_text()
REF = re.compile(r"- '?(?:textbox|combobox|searchbox|spinbutton|checkbox|button)\b[^\n]*\[ref=(\w+)\]")
STYLE = """<style>
.title { font-size: 22px } .bold { font-weight: 700 } .field { margin: 8px 0 }
.unseen { position: absolute; width: 1px; height: 1px; overflow: hidden; clip: rect(0 0 0 0) }
</style>"""


def field(label: str, name: str, kind: str = "text") -> str:
    at = name.replace("/", "-").replace("+", "")
    return f'<div class="field"><label for="f-{at}">{label}</label> <input id="f-{at}" type="{kind}" name="{name}"></div>'


def person(mark: str, fill: bool) -> str:
    """The fields of one person: whether they are to be filled."""
    plus = "+" if fill else ""
    return field("First name", f"{plus}name.given/{mark}") + field("Phone", f"{plus}phone/{mark}")


def home(mark: str, fill: bool) -> str:
    plus = "+" if fill else ""
    return field("Street", f"{plus}address.line1/{mark}") + field("City", f"{plus}address.city/{mark}")


def everything(fill: bool) -> str:
    plus, mark = ("+", "own") if fill else ("", "other")
    details = [("First name", "name.given"), ("Last name", "name.family"), ("Phone", "phone"), ("Email", "email"), ("Date of birth", "dob")]
    return "".join(field(label, f"{plus}{key}/{mark}") for label, key in details)


def hints(fill: bool) -> str:
    return "".join(f'<input placeholder="{label}" name="{"+" if fill else ""}{key}">' for label, key in [("First name", "name.given"), ("Last name", "name.family"), ("Phone", "phone")])


def row(label: str, name: str) -> str:
    return f"<tr><td>{label}</td><td><input name='{name}'></td></tr>"


def page(inner: str, title: str = "Form") -> str:
    return f"<!doctype html><title>{title}</title>{STYLE}<main><form action='https://portal.example/send' method='post'>{inner}<button>Send</button></form></main>"


FILLER = "<p>Please read this first.</p>" * 14

PAGES: dict[str, str | tuple[str, str]] = {
    # Marks of a part, all of which a person sees as its title.
    "headings": page("<h2>Patient</h2>" + person("a", True) + "<h2>Emergency contact</h2>" + person("b", False)),
    "legends": page(f"<fieldset><legend>Your details</legend>{person('a', True)}</fieldset><fieldset><legend>Employer</legend>{person('b', False)}</fieldset>"),
    "lines drawn as titles": page(f"<div class='title'>Your details</div>{person('a', True)}<div class='title'>Next of kin</div>{person('b', False)}"),
    "bold lines": page(f"<p><b>Applicant</b></p>{person('a', True)}<p><b>Co-applicant</b></p>{person('b', False)}"),
    "bold by style": page(f"<div class='bold'>Applicant</div>{person('a', True)}<div class='bold'>Co-applicant:</div>{person('b', False)}"),
    "named regions": page(f"<section aria-label='Patient'>{person('a', True)}</section><section aria-label='Guarantor'>{person('b', False)}</section>"),
    "parts that open": page(f"<details open><summary>Your details</summary>{person('a', True)}</details><details open><summary>Emergency contact</summary>{person('b', False)}</details>"),
    "a button that opens a part": page(f"<button type='button' aria-expanded='true'>Your details</button>{person('a', True)}<button type='button' aria-expanded='true'>Your spouse</button>{person('b', False)}"),
    "the person's part second": page(f"<h2>Employer</h2>{person('a', False)}<h2>Your details</h2>{person('b', True)}"),
    # What is under what.
    "a smaller title in somebody's part": page(f"<h2>Emergency contact</h2>{field('First name', 'name.given/a')}<h3>Address</h3>{field('City', 'address.city')}<h3>How to reach them</h3>{field('Phone', 'phone/a')}"),
    "a part beside somebody's that does not say whose": page(f"<h2>Your details</h2>{field('First name', '+name.given')}<h2>Employer</h2>{field('Company', 'name.full')}<h2>Address</h2>{field('City', 'address.city')}"),
    "a new part after somebody's group": page(f"<fieldset><legend>Emergency contact</legend>{field('First name', 'name.given')}</fieldset>{field('Email', '+email')}"),
    "the page is about somebody else": page(f"<h1>Emergency contact form</h1>{person('a', False)}"),
    "a referral page with the patient's part": page(f"<h1>Physician referral</h1><h2>Patient</h2>{person('a', True)}<h2>Referring physician</h2>{person('b', False)}"),
    "a clinic's own page": page(f"<h1>Springfield Family Clinic</h1><h2>New patient</h2>{person('a', True)}"),
    "a company's own page": page(f"<h1>Harbor Supplies Ltd</h1>{person('a', True)}", "Harbor Supplies"),
    "another company's part": page(f"<h1>Rental</h1><h2>Your details</h2>{person('a', True)}<h2>Harbor Supplies Ltd</h2>{person('b', False)}"),
    "a heading that is a name": page(f"<h1>Family</h1><h2>Imani Asante</h2>{person('a', True)}<h2>Dr. Greta Lindahl</h2>{person('b', False)}"),
    # The part of the page that the model is given does not have the heading.
    "a heading far above": page(f"<h2>Emergency contact</h2>{FILLER}{person('a', False)}"),
    "a line far above": page(f"<div class='title'>Your spouse</div>{FILLER}{person('a', False)}"),
    "a body by what the person has to do with it": page(f"<fieldset><legend>Patient</legend>{person('a', True)}</fieldset><fieldset><legend>Pharmacy you are leaving</legend>{person('b', False)}{field('City', 'address.city')}</fieldset>"),
    # Asked for twice.
    "twice, and one part is the person's": page(f"<h2>Traveler</h2>{person('a', True)}<h2>Extras</h2>{person('b', False)}"),
    "twice, and nobody says whose": page(f"<h2>Party A</h2>{person('a', False)}<h2>Party B</h2>{person('b', False)}"),
    "twice, and nothing speaks of two people": page(f"<h2>Quote</h2>{person('a', False)}<h2>Callback</h2>{person('b', False)}"),
    "twice in one part": page(f"<h2>Quote</h2>{person('a', True)}{person('b', False)}"),
    "two parts of the person's": page(f"<h2>Your details</h2>{person('a', True)}<h2>Shipping address</h2>{person('b', True)}"),
    "patient and member": page(f"<h2>Patient</h2>{person('a', False)}<h2>Member</h2>{person('b', False)}"),
    "an email and its confirmation": page(f"<h2>Account</h2>{field('Email', '+email/a')}{field('Confirm email', '+email/b')}"),
    "a telephone at home and a mobile": page(f"<h2>Contact</h2>{field('Home phone', 'phone/a')}{field('Mobile phone', '+phone/b')}"),
    "two forms": f"<!doctype html>{STYLE}<form action='https://portal.example/a'><h2>Quote</h2>{person('a', True)}<button>Send</button></form>{FILLER}<form action='https://portal.example/b'><h2>Callback</h2>{field('Email', '+email')}<button>Call</button></form>",
    # What the field is called.
    "named in the label": page(field("Emergency contact name", "name.full/a") + field("Employer phone", "phone/a") + field("Email", "+email")),
    "named where only a person reads it": page("<div>Your spouse's name</div><input aria-label='Name' name='name.full/a'><div>Email</div><input aria-label='Email' name='+email'>"),
    "named only in the markup": page("<div>Name</div><input aria-label='Name' id='emergencyContactName' name='name.full/a'><div>Email</div><input aria-label='Email' name='+email'>"),
    "bold labels that are no titles": page("<div class='bold'>Employer</div><input aria-label='Employer' name='x'><div class='bold'>Phone</div><input aria-label='Phone' name='+phone'><div class='bold'>First name</div><input aria-label='First name' name='+name.given'>"),
    "a bold title and hints alone": page("<div class='bold'>Emergency contact</div><input placeholder='First name' name='name.given'><input placeholder='Phone' name='phone'>"),
    "a word in a sentence": page(f"<p>Your <b>employer</b> will not see this.</p>{person('a', True)}"),
    "a table of labels": page("<table><tr><th>Doctor</th><td><input aria-label='Doctor' name='x'></td></tr><tr><th>Phone</th><td><input aria-label='Phone' name='+phone'></td></tr></table>"),
    # The browser and the page's text do not have the same heading.
    "a heading that changed after the page was read": (page(f"<h2>Your details</h2>{person('a', False)}"), "document.querySelector('h2').textContent = 'Booking'"),
    "a heading that came after the page was read": (page(f"<h2>Your details</h2><p id='p'></p>{person('a', False)}"), "document.querySelector('#p').innerHTML = '<h2>Extras</h2>'"),
    "a heading only a screen reader hears": page(f"<h2 class='unseen'>Contact form</h2>{person('a', True)}"),
    "somebody's heading only a screen reader hears": page(f"<h2 class='unseen'>Emergency contact</h2>{person('a', False)}"),
    "a heading that is kept from screen readers": page(f"<h2>Booking</h2><h2 aria-hidden='true'>Spouse</h2>{person('a', False)}"),
    "a heading with an icon": page(f"<h2><span aria-hidden='true'>★</span> Your details <span class='unseen'>(open)</span></h2>{person('a', True)}"),
    # Titles that are on no list of others, and ordinary ones that are unusual.
    "a title nobody could list": page(f"<h2>Your details</h2>{person('a', True)}<h2>The one who collects the keys</h2>{person('b', False)}"),
    "a place nobody could list": page(f"<h2>Contact details</h2>{person('a', True)}{field('City', '+address.city/a')}<h2>Where the piano stands now</h2>{field('City', 'address.city/b')}{field('Contact name', 'name.full/b')}"),
    "a drive home": page(f"<h2>Patient</h2>{person('a', True)}<h2>Somebody to drive you home</h2>{field('Name', 'name.full/b')}{field('Phone', 'phone/b')}{field('Email', 'email/b')}"),
    "asked for once, of the person's gardener": page(f"<h2>About you</h2>{field('First name', '+name.given')}{field('Email', '+email')}<h2>Your gardener</h2>{field('Phone', 'phone')}"),
    "asked for once, of the place it is for": page(f"<h2>Your details</h2>{person('a', True)}<h2>The hall for the concert</h2>{field('City', 'address.city')}"),
    "the person's gardener alone": page(f"<h1>Your gardener</h1>{person('a', False)}"),
    "one title for two, and neither says": page(f"<h2>Old owner</h2>{person('a', False)}<h2>New owner</h2>{person('b', False)}"),
    "somebody's detail named in the label": page(f"<h2>Your details</h2>{person('a', True)}{field('Phone of the plumber', 'phone/b')}{field('The neighbour upstairs: name', 'name.full/b')}"),
    "spread over parts": page(f"<h2>Personal details</h2>{field('First name', '+name.given')}<h2>How to reach you</h2>{field('Phone', '+phone')}{field('Email', '+email')}<h2>Where you live</h2>{field('City', '+address.city')}"),
    "spread, with a thing of the person's": page(f"<h2>Your details</h2>{person('a', True)}<h2>Your trip</h2>{field('Email', '+email')}"),
    "say hello": page(f"<h1>Say hello</h1>{person('a', True)}"),
    "a kitchen": page(f"<h1>Let's plan your kitchen</h1>{person('a', True)}"),
    "a camp": page(f"<h1>Register for camp</h1>{person('a', True)}<h2>Emergency contact</h2>{person('b', False)}"),
    "somebody new": page(f"<h1>Refer somebody new</h1>{person('a', False)}<h2>Emergency contact</h2>{person('b', False)}"),
    "a camp for a child": page(f"<h1>Register your child</h1>{person('a', False)}<h2>Emergency contact</h2>{person('b', False)}"),
    # Details of another time, on an ordinary form for one person.
    "an earlier address": page(f"<h1>Rental application</h1><h2>Your details</h2>{person('a', True)}<h2>Present address</h2>{home('now', True)}<h2>Former address</h2>{home('then', False)}"),
    "an earlier address alone": page(f"<h1>Where did you live until now?</h1>{home('then', False)}"),
    "an earlier address, asked for once": page(f"<h2>Your details</h2>{person('a', True)}<h2>Last known residence</h2>{home('then', False)}"),
    "an earlier address drawn as a title": page(f"<div class='title'>Your details</div>{person('a', True)}<div class='title'>Old address</div>{home('then', False)}"),
    "a move": page(f"<h1>We have moved</h1><h2>Your details</h2>{person('a', True)}<fieldset><legend>Old home</legend>{home('then', False)}</fieldset><fieldset><legend>New home</legend>{home('next', False)}</fieldset>"),
    "a place of birth": page(f"<h2>Personal details</h2>{person('a', True)}<h2>Place of birth</h2>{field('City', 'address.city')}"),
    "a name before": page(f"<h2>Your details</h2>{person('a', True)}{field('Email', '+email')}<h2>Name at birth</h2>{field('First name', 'name.given/b')}{field('Last name', 'name.family/b')}"),
    "said in the label": page(f"<h2>Your details</h2>{field('Street address', '+address.line1/a')}{field('Former street address', 'address.line1/b')}{field('City (previous address)', 'address.city/b')}{field('Maiden name', 'name.family/b')}{field('Last name', '+name.family/a')}"),
    "said in the markup alone": page("<div>City</div><input aria-label='City' id='prevAddressCity' name='address.city'><div>Email</div><input aria-label='Email' name='+email'>"),
    "a part after an earlier address": page(f"<h2>Your details</h2>{field('First name', '+name.given')}<h2>Former address</h2>{home('then', False)}<h2>How to reach you</h2>{field('Phone', '+phone')}{field('Email', '+email')}"),
    "a new patient": page(f"<h1>New patient</h1>{person('a', True)}{home('now', True)}"),
    "name and date of birth": page(f"<h2>Name and date of birth</h2>{field('First name', '+name.given')}{field('Last name', '+name.family')}{field('Date of birth', '+dob')}<h2>Where you live</h2>{home('now', True)}"),
    # Dates, and one number for two fields.
    "a date that is no birth date": page(f"<h2>Your details</h2>{person('a', True)}<h2>Delivery</h2>{field('Date', 'when/a')}<h2>Signature</h2>{field('Date (MM/DD/YYYY)', 'when/b')}{field('Day', 'when.day/b')}"),
    "a browser's own date field with no more than a date": page(f"{person('a', True)}{field('Date', 'when', 'date')}"),
    "a birth date in three": page("<fieldset><legend>Date of birth</legend>" + field("Month", "+dob.month") + field("Day", "+dob.day") + field("Year", "+dob.year") + "</fieldset>" + field("Email", "+email")),
    "a birth date in three with a line before it": page("<p>Date of birth</p>" + "".join(f"<input aria-label='{part}' name='+when.{part.lower()}'>" for part in ("Month", "Day", "Year")) + "<p>Date of arrival</p>" + "".join(f"<input aria-label='{part}' name='when.{part.lower()}/b'>" for part in ("Month", "Day", "Year"))),
    "a birth date under its title": page(f"<h2>When were you born?</h2>{field('Date', '+when')}"),
    "a birth date in the markup": page("<div>Date</div><input aria-label='Date' id='applicantDob' name='+when'>"),
    "a birth date in another language": page(f"{field('Fecha de nacimiento', '+when', 'date')}"),
    "a telephone at home and one at work": page(f"<h2>Your details</h2>{field('Home phone', '+phone/a')}{field('Work phone', 'phone/b')}"),
    "a telephone and one at work": page(f"<h2>Your details</h2>{field('Work phone', 'phone/b')}{field('Phone', '+phone/a')}{field('Work email', 'email/b')}{field('Personal email', '+email/a')}"),
    "a telephone at work alone": page(f"<h2>Your details</h2>{field('First name', '+name.given')}{field('Work email', '+email')}{field('Work phone', '+phone')}"),
    "a second telephone": page(f"<h2>Your details</h2>{field('Phone', '+phone/a')}{field('Second phone', 'phone/b')}{field('Other phone', 'phone/c')}{field('Fax or phone', 'phone/d')}"),
    "a telephone by day and by night": page(f"<h2>Your details</h2>{field('Daytime phone', '+phone/a')}{field('Evening phone', 'phone/b')}"),
    "the same question in two parts of the person's": page(f"<h2>Contact</h2>{field('Phone', '+phone/a')}{field('Email', '+email')}<h2>Delivery</h2>{field('City', '+address.city')}{field('Phone number', '+phone/b')}"),
    # A spare one, whose it is by the hint alone, a series, and titles that say something else.
    "a spare number asked for alone": page(f"<h2>Your details</h2>{field('First name', '+name.given')}{field('Spare number', 'phone')}{field('Recovery email', 'email')}"),
    "whose it is by the hint alone": page("<h2>Gift card</h2><label for='g'>Name</label><input id='g' placeholder='Who gets it?' name='name.full'><label for='m'>Email</label><input id='m' placeholder='you@example.com' name='+email'>"),
    "a series of names": page(f"<h1>Sign the team up</h1>{field('Name 1', '+name.full/a')}{field('Name 2', 'name.given/b')}{field('Name 3', 'name.full/c')}{field('Email', '+email')}"),
    "a name in its parts and whole": page(f"<h1>Order</h1>{field('First name', '+name.given')}{field('Last name', '+name.family')}{field('Full name', '+name.full/a')}{field('Name on the badge', 'name.full/b')}{field('Name on the card', '+name.full/c')}"),
    "reached before the visit": page(f"<h1>How to reach you before the visit</h1>{field('Email', '+email')}{field('Phone', '+phone')}"),
    "a change of address": page(f"<h1>Change of address</h1>{field('Full name', '+name.full')}{field('Email', '+email')}{home('next', False)}"),
    "a change of name": page(f"<h1>Change your name</h1>{field('Email', '+email')}{field('Full name', 'name.full')}"),
    # One value into one field, for every kind, and labels with a condition.
    "a team": page(f"<h1>Enter the cup</h1>{field('Player 1 name', '+name.full/a')}{field('Player 2 name', 'name.full/b')}{field('Player 3 name', 'name.given/c')}{field('Email', '+email')}"),
    "a plain name after another": page(f"<h1>Order a cake</h1>{field('Name in icing', 'name.full/b')}{field('Name', '+name.full/a')}{field('Phone', '+phone')}"),
    "a second first name": page(f"<h1>Join</h1>{field('First name', '+name.given/a')}{field('Last name', '+name.family/a')}{field('Stage first name', 'name.given/b')}"),
    "two cities in one part": page(f"<h1>Book a van</h1>{field('City', '+address.city/a')}{field('City to unload in', 'address.city/b')}{field('Phone', '+phone')}"),
    "two birth dates in one part": page(f"<h1>Travel cover</h1>{field('Date of birth', '+when/a')}{field('Date of birth of the second to go', 'when/b')}{field('Email', '+email')}"),
    "an address in its lines": page(f"<h1>Your details</h1>{field('Address line 1', '+address.line1')}{field('Town', '+address.city')}{field('Date of birth', '+when')}"),
    "a case in the label": page(f"<h1>Your account</h1>{field('First name', '+name.given')}{field('Email to use if you lose access', 'email')}{field('Phone, should the courier get lost', 'phone')}"),
    "no case in the label": page(f"<h1>Book</h1>{field('What should we call you?', 'x')}{field('Phone (we ring only if there is a question)', '+phone')}{field('Email', '+email')}"),
    # Whole forms, as they are found, with the person's details named in every field.
    "a patient's intake": page("<h1>New Patient Intake Form</h1><h2>Patient Information</h2>" + everything(True) + field("Address", "+address.line1") + field("City", "+address.city") + "<h2>Emergency Contact</h2>" + field("Name", "name.full/a") + field("Phone", "phone/b") + "<h2>Insurance</h2>" + field("Insurance company", "name.full/c") + field("Subscriber's name", "name.full/d") + field("Subscriber date of birth", "dob/d") + "<h2>Primary Care Physician</h2>" + field("Name", "name.full/e") + field("Phone", "phone/e") + "<h2>Signature</h2>" + field("Printed name", "name.full/f") + field("Date", "dob/f")),
    "a job application": page("<h1>Job application</h1><div class='title'>Personal details</div>" + everything(True) + "<div class='title'>Most recent employer</div>" + field("Company", "name.full/a") + field("Phone", "phone/b") + field("City", "address.city/b") + field("Manager", "name.full/b") + "<div class='title'>References</div><div class='bold'>Reference 1</div>" + field("Full name", "name.full/c") + field("Email", "email/c") + "<div class='bold'>Reference 2</div>" + field("Full name", "name.full/d") + field("Email", "email/d")),
    "a loan": page("<h1>Loan application</h1><fieldset><legend>Borrower</legend>" + everything(True) + "</fieldset><fieldset><legend>Co-borrower</legend>" + everything(False) + "</fieldset><fieldset><legend>Employment</legend>" + field("Employer name", "name.full/b") + field("Phone", "phone/b") + "</fieldset>"),
    "a flat": page("<h1>Rental Application</h1><h3>Applicant</h3>" + everything(True) + "<h3>Current landlord</h3>" + field("Name", "name.full/a") + field("Phone", "phone/b") + "<h3>Additional occupants</h3>" + field("Full name", "name.full/c") + field("Date of birth", "dob/c")),
    "two guests with hints alone": page("<h1>Register for the Spring Gala</h1><p class='bold'>Attendee 1</p>" + hints(True) + "<p class='bold'>Attendee 2</p>" + hints(False)),
    "a pupil": page("<h1>Enrollment</h1><h2>Student</h2>" + person("a", False) + "<h2>Parent / Guardian 1</h2>" + person("b", False) + "<h2>Parent / Guardian 2</h2>" + person("c", False)),
    "a supplier": page("<h1>Become a supplier</h1><h2>Company details</h2>" + field("Company name", "name.full") + field("Address", "address.line1") + field("Phone", "phone/b") + "<h2>Your contact details</h2>" + everything(True)),
    "a present": page("<h1>Checkout</h1><h2>Your details</h2>" + person("a", True) + "<h2>Recipient</h2>" + person("b", False) + field("Address", "address.line1")),
    "a claim laid out as a table": page("<h1>Claim</h1><table><tr><th colspan=2>Claimant</th></tr>" + row("Name", "+name.full/a") + row("Phone", "+phone/a") + "<tr><th colspan=2>Other driver</th></tr>" + row("Name", "name.full/b") + row("Phone", "phone/b") + "<tr><th colspan=2>Witness</th></tr>" + row("Name", "name.full/c") + row("Phone", "phone/c") + "</table>"),
    "an appointment for somebody else": page("<h1>Appointment for someone else</h1><h2>About you</h2>" + everything(True) + "<h2>About the person you are booking for</h2>" + everything(False)),
    "steps": page("<h1>Book an appointment</h1><h2>1. Choose a service</h2><p>With your doctor</p><h2>2. Your details</h2>" + everything(True) + "<h2>3. Referring provider (optional)</h2>" + field("Name", "name.full/a") + field("Fax", "phone/b")),
    # Ordinary pages.
    "sign up": page(f"<h1>Create your account</h1>{field('First name', '+name.given')}{field('Email', '+email')}{field('Phone', '+phone')}"),
    "a checkout": page(f"<h1>Checkout</h1><h2>Contact</h2>{field('Email', '+email')}<h2>Delivery</h2>{field('First name', '+name.given')}{field('City', '+address.city')}{field('Phone', '+phone')}"),
    "a booking with no headings": page(person("a", True)),
    "a rem of ten pixels": page(f"<style>html {{ font-size: 10px }} body {{ font-size: 16px }}</style><p>Tell us how to reach you</p>{person('a', True)}<p>We answer within a day</p>{field('Email', '+email')}"),
    "titles as names take the place of a document's own": page(f"<img name='createTreeWalker'><img name='body'><img name='querySelectorAll'><h2>Your details</h2>{person('a', True)}<h2>Employer</h2>{person('b', False)}"),
}


def main(kind: str = "chromium", program: str | None = None) -> None:
    out = []
    with sync_playwright() as playwright:
        browser = getattr(playwright, kind).launch(executable_path=program)
        tab = browser.new_page(viewport={"width": 1100, "height": 800})
        for name, given in PAGES.items():
            html, after = given if isinstance(given, tuple) else (given, "")
            tab.set_content(html)
            text = tab.aria_snapshot(mode="ai")
            if after:
                tab.evaluate(after)
            looks = {ref: json.dumps(tab.locator(f"aria-ref={ref}").evaluate(PROBE), ensure_ascii=False, separators=(",", ":")) for ref in REF.findall(text)}
            out.append({"page": name, "title": tab.title(), "text": text, "looks": looks})
        browser.close()
    path = Path(__file__).with_name("parts.json")
    if kind == "chromium":
        path.write_text(json.dumps(out, ensure_ascii=False, indent=1) + "\n")
        print(f"{len(out)} pages")
        return
    titles = lambda page: [[(t["text"], t["holds"], t["open"], t["seen"]) for t in json.loads(look)["titles"]] for look in page["looks"].values()]  # noqa: E731
    known = {page["page"]: page for page in json.loads(path.read_text())}
    differ = [page["page"] for page in out if titles(page) != titles(known[page["page"]])]
    print(f"{len(out) - len(differ)} of {len(out)} pages the same in {kind}", *differ, sep="\n  ")
    sys.exit(bool(differ))


if __name__ == "__main__":
    main(*sys.argv[1:])
