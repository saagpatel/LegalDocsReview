"""Made-up office leases, typed the untidy way old filings are.

Every name, number and sentence is invented. The true clause boundaries come
back with the page, so the splitter can be marked against them.
"""

import random

TOPICS = [
    ("Premises", "Landlord leases to Tenant the office space shown on the attached plan"),
    ("Term", "the Term begins on the Commencement Date and runs for sixty months"),
    ("Base Rent", "Tenant shall pay rent in advance on the first day of each month"),
    ("Security Deposit", "Tenant shall leave a deposit that Landlord may apply to unpaid rent"),
    ("Use", "Tenant shall use the Premises only for general office work"),
    ("Utilities", "Landlord shall supply power, water and heat during Business Hours"),
    ("Repairs", "Tenant shall keep the interior in good order and mend what it breaks"),
    ("Alterations", "Tenant shall not alter the Premises without written consent"),
    ("Insurance", "Tenant shall carry liability insurance naming Landlord"),
    ("Indemnity", "Tenant shall hold Landlord harmless from claims arising from its use"),
    ("Assignment", "Tenant shall not assign this Lease without consent"),
    ("Entry", "Landlord may enter on one day of notice to inspect the Premises"),
    ("Damage by Fire", "if the Building burns, rent abates until it is rebuilt"),
    ("Condemnation", "if a public body takes the Premises, this Lease ends"),
    ("Default", "Tenant is in default when rent is ten days late"),
    ("Remedies", "after a default Landlord may end this Lease and retake the Premises"),
    ("Holding Over", "a Tenant who stays past the Term owes one and a half times the rent"),
    ("Parking", "Tenant may use twelve parking places in the garage"),
    ("Signs", "Tenant shall hang no sign that can be seen from the street"),
    ("Notices", "notices go by courier to the addresses on the first page"),
    ("Quiet Enjoyment", "a Tenant who pays rent may hold the Premises undisturbed"),
    ("Governing Law", "the law of the state where the Building stands governs this Lease"),
]
FILLER = [
    "Tenant acknowledges that the Building is shared and that quiet matters to the other tenants.",
    "Landlord may set fair rules for the common areas and change them on thirty days of notice.",
    "Nothing in this clause limits any right that Tenant holds under Section {other}.",
    "The parties agree that time matters and that a late act of Tenant is still an act of Tenant.",
    "Rent for part of a month is worked out by the day, using a month of thirty days.",
    "Tenant shall do so at its own cost, and Landlord shall not refuse consent without a reason.",
]


RULES = "Exhibit C - Rules and Regulations"


def lease(seed: int, style: str, extra: list[tuple[str, str]] = (), dots: bool = True) -> tuple[str, list[tuple[str, str]]]:
    """A web page, and the (number, heading) of each clause really in it.

    Behind the signatures comes an exhibit with forty numbered rules. `dots`
    says whether the contents show page numbers.
    """
    dice = random.Random(seed)
    topics = TOPICS[:3] + dice.sample(TOPICS[3:], len(TOPICS) - 3) + list(extra)
    name = f"Sample Tower {seed}"
    page = [
        "<html><head><title>EX-10.1</title><style>p {margin:0}</style></head><body>",
        '<p align="center"><b>OFFICE LEASE</b></p>',
        f"<p>This Lease is made between Example Holdings {seed}, as Landlord, and Sample Co. {seed}, as Tenant.</p>",
        "<p><b>TABLE OF CONTENTS</b></p>",
    ]
    for number, (heading, _) in enumerate(topics, 1):
        page.append(f"<p>{number}. {heading}{f' . . . . . . . . {number + 2}' if dots else ''}</p>")
    page.append(f"<p>{RULES}</p>")
    truth = []
    for number, (heading, demand) in enumerate(topics, 1):
        shown = f"{number}"
        body = [f"{demand[0].upper()}{demand[1:]}."]
        body += [line.format(other=dice.randint(1, 30)) for line in dice.choices(FILLER, k=dice.randint(6, 11))]
        body.insert(3, f"This applies to suite {dice.randint(100, 999)} of {name} from the year {dice.randint(1990, 2030)}.")
        text = " ".join(body)
        if style == "article":
            page.append(f"<div align=center><font size=2>ARTICLE {number}<br>{heading.upper()}</font></div>")
            page.append(f"<p>&nbsp;&nbsp;&nbsp;{number}.1&nbsp;&nbsp;<u>{heading}</u>.&nbsp; {text}</p>")
            shown = f"{number}.1"
        elif style == "table":
            page.append(f"<table><tr><td>{number}.</td><td><b>{heading}</b>. {text[:200]}\n{text[200:]}</td></tr></table>")
        else:
            page.append(f"<p><b>{number}.</b>&#160;<b><u>{heading}</u></b>. {text}</p>")
        truth.append((shown, heading))
        if number % 5 == 1:
            # A list that restarts at 1 inside a clause is not a new clause.
            page.append("<p>(a) Tenant shall ask first; and</p><p>1. in writing, with a plan attached;</p>")
            page.append("<p>2. At least ten days before the work starts, and with the name of the builder;</p>")
            page.append("<p>3. with proof that the builder is insured, on the form that Landlord hands out.</p>")
        if number % 3 == 0:
            page.append(f"<p align=center>- {number // 3} -</p><hr><p>{name} Office Lease</p>")
    page.append("<p>IN WITNESS WHEREOF, Landlord and Tenant have signed this Lease.</p><p>By: ____________</p>")
    page.append(f"<hr><p>{RULES}</p>")
    page += [f"<p>{n}. Quiet Hall {n}. Nobody shall block hall number {n} of the Building at any hour.</p>" for n in range(1, 41)]
    page.append("</body></html>")
    return "\n".join(page), truth
