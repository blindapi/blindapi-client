//! The words by which a title or a label is told to be the person's or somebody else's
//! ([`crate::whose`]), in English, in lower case and in the singular.

/// Words that are about another person wherever they stand.
pub const OTHERS: [&str; 58] = [
    "kin", "spouse", "husband", "wife", "guarantor", "guardian", "beneficiary", "dependent", "policyholder", "coapplicant", "coborrower", "cosigner", "cosignatory", "cobuyer", "coowner", "referring", "referral", "referred", "referrer", "witness",
    "mother", "father", "parent", "son", "daughter", "sibling", "brother", "sister", "friend", "caregiver", "carer", "supervisor", "colleague", "teacher", "roommate", "flatmate", "attorney", "lawyer", "solicitor", "trustee", "executor", "nominee", "recipient",
    "fiance", "relative", "neighbour", "neighbor", "deceased", "victim", "defendant", "respondent", "sponsor", "recruiter", "proxy", "midwife", "veterinarian", "pcp", "gp",
];

/// The same, in a title only: in a field's label they are mostly about something else.
pub const OTHERS_IN_TITLES: [&str; 9] = ["notify", "else", "backup", "trusted", "responsible", "honor", "honour", "memory", "pickup"];

/// Bodies, and people by their work. In a title they count where it is about nothing else: "Employer
/// details" is, and "Springfield Family Clinic" is only whose page it is.
pub const BODIES: [&str; 58] = [
    "employer", "company", "business", "organization", "firm", "vendor", "supplier", "seller", "merchant", "agency", "agent", "broker", "realtor", "insurance", "insurer", "payer", "school", "university", "college", "institution", "landlord", "lender",
    "contractor", "dealer", "manufacturer", "workplace", "employment", "work", "job", "office", "doctor", "physician", "provider", "dentist", "therapist", "nurse", "specialist", "pharmacy", "pharmacist", "clinic", "hospital", "practice", "facility",
    "reference", "referee", "partner", "insured", "subscriber", "child", "manager", "representative", "carrier", "policy", "coverage", "pet", "team", "coach", "reception",
];

/// Words that say nothing about whose a part is.
pub const GLUE: [&str; 75] = [
    "the", "a", "an", "of", "for", "at", "to", "and", "or", "if", "any", "in", "on", "who", "that", "this", "is", "are", "your", "you", "our", "s", "detail", "information", "info", "data", "contact", "name", "full", "phone", "telephone", "number",
    "email", "address", "section", "part", "step", "page", "form", "please", "enter", "provide", "give", "tell", "us", "about", "applicable", "optional", "required", "necessary", "current", "present", "main", "primary", "preferred", "family", "care", "health",
    "medical", "dental", "vision", "person", "most", "recent", "treating", "attending", "last", "old", "next", "future", "usual", "nearest", "chosen", "favorite", "favourite",
];

/// The same beside a body's name: "Applicant's employer", "Professional references", "Work history".
pub const GLUE_OF_BODIES: [&str; 10] = ["billing", "personal", "professional", "legal", "registered", "hiring", "history", "local", "new", "assigned"];

/// Words that say nothing of anybody, in a title that is the person's.
pub const NEUTRAL: [&str; 100] = [
    "the", "a", "an", "about", "of", "for", "at", "to", "and", "or", "in", "on", "with", "by", "is", "are", "do", "can", "we", "us", "how", "where", "what", "when", "should", "own", "tell", "enter", "fill", "provide", "give", "add", "update", "edit", "complete",
    "please", "step", "part", "section", "page", "optional", "required", "detail", "information", "info", "data", "first", "last", "full", "name", "surname", "contact", "phone", "telephone", "mobile", "number", "email", "mail", "call", "reach", "get", "touch",
    "address", "street", "city", "town", "live", "home", "residential", "residence", "postal", "mailing", "permanent", "current", "present", "date", "birth", "birthday", "online", "form", "create", "join", "log", "sign", "up", "out", "check", "main", "primary",
    "general", "basic", "demographic", "personal", "send", "ship", "deliver", "it", "order", "receipt", "invoice",
];

/// What a person has on a form, beside details: "Your order" is no part of somebody else's where the
/// page asks for nothing twice.
pub const THINGS: [&str; 94] = [
    "trip", "journey", "stay", "visit", "appointment", "application", "request", "message", "question", "enquiry", "inquiry", "quote", "subscription", "membership", "ticket", "seat", "table", "cart", "basket", "purchase", "plan", "feedback", "comment", "review", "claim",
    "case", "offer", "free", "trial", "guide", "download", "copy", "newsletter", "preference", "setting", "password", "username", "event", "course", "class", "lesson", "session", "meeting", "demo", "project", "idea", "story", "vote", "donation", "gift", "card", "refund",
    "return", "delivery", "today", "now", "start", "begin", "reserve", "choose", "place", "spot", "callback", "estimate", "consultation", "test", "result", "report", "survey", "answer", "choice", "selection", "interest", "need", "experience", "skill", "education",
    "availability", "language", "device", "computer", "website", "site", "support", "issue", "problem", "complaint", "travel", "holiday", "vacation", "flight", "hotel", "room", "tour",
];

/// The person a page is for.
pub const YOU: [&str; 6] = ["your", "you", "my", "me", "myself", "yourself"];

/// What the person a page is for is on it.
pub const MAIN: [&str; 36] = [
    "patient", "applicant", "client", "customer", "member", "employee", "student", "candidate", "registrant", "attendee", "guest", "user", "tenant", "resident", "borrower", "buyer", "purchaser", "driver",
    "traveler", "passenger", "participant", "volunteer", "sender", "cardholder", "donor", "visitor", "claimant", "complainant", "petitioner", "enrollee", "shopper", "renter", "caller", "holder", "player", "runner",
];

/// What a part is for that is the person's own.
pub const LIKELY: [&str; 19] = ["personal", "shipping", "delivery", "billing", "payment", "checkout", "account", "login", "signin", "signup", "register", "registration", "profile", "identity", "card", "newsletter", "subscribe", "booking", "reservation"];

pub const WEAK: [&str; 11] = ["contact", "home", "residential", "mailing", "postal", "address", "permanent", "demographic", "basic", "general", "name"];

/// Words that make another of something: a "secondary contact" and "additional drivers" are others.
pub const ANOTHER: [&str; 12] = ["second", "secondary", "additional", "other", "another", "previous", "former", "prior", "alternate", "alternative", "joint", "third"];

/// What there can be another of. ("Additional information" is no other person's.)
pub const ROLES: [&str; 26] = [
    "applicant", "person", "people", "driver", "traveler", "passenger", "guest", "contact", "adult", "owner", "borrower", "buyer", "parent", "tenant", "resident", "occupant", "insured", "member", "attendee", "holder", "patient", "participant",
    "customer", "child", "signer", "individual",
];

/// Endings of a company's name.
pub const COMPANY: [&str; 15] = ["ltd", "limited", "inc", "incorporated", "llc", "llp", "plc", "gmbh", "corp", "corporation", "bv", "pty", "ag", "co", "sarl"];

pub const TITLES: [&str; 7] = ["dr", "mr", "mrs", "ms", "miss", "prof", "rev"];

/// First names that are no words of a heading. A heading of two or three capitalised words that begins
/// with one is somebody's name. It is a short list: most names are not told.
pub const FIRST_NAMES: [&str; 96] = [
    "aaron", "adam", "ahmed", "alan", "albert", "alex", "alice", "amanda", "amy", "ana", "andrea", "andrew", "angela", "anna", "anne", "anthony", "antonio", "barbara", "benjamin", "brian", "carlos", "carol", "caroline", "catherine", "charles", "charlotte",
    "chen", "christine", "christopher", "daniel", "david", "deborah", "diana", "dmitri", "donald", "edward", "elena", "elizabeth", "emily", "emma", "eric", "fatima", "francesca", "george", "hannah", "helen", "henry", "ibrahim", "isabel", "james", "jane",
    "jason", "jennifer", "jessica", "joan", "john", "jonah", "jonathan", "jose", "joseph", "juan", "julia", "karen", "kenneth", "kevin", "laura", "linda", "lisa", "luis", "maria", "marie", "margaret", "martha", "mary", "matthew", "michael", "mohammed",
    "nancy", "nicole", "olivia", "patricia", "paul", "peter", "priya", "rachel", "rebecca", "richard", "robert", "sandra", "sarah", "sophia", "stephen", "susan", "thomas", "victoria", "william",
];
