"""A made-up pile where the same demand is worded three ways, with odd ones hidden in it.

Every sentence is invented. Each demand carries a key, so grouping can be marked
against the truth: two sentences belong together only if their keys match.
"""

import random
from dataclasses import dataclass

# topic -> demand key -> wordings
ORDINARY: dict[str, dict[str, tuple[str, str, str]]] = {
    "Premises": {
        "measure": (
            "Tenant accepts the floor area stated above and shall not ask for it to be measured again.",
            "The stated number of square feet is final, and Tenant waives any right to have the space remeasured.",
            "Neither the rent nor any other term changes if a later survey of the Premises shows a different size.",
        ),
        "as-is": (
            "Tenant takes the Premises as they stand, and Landlord need not do any work before Tenant moves in.",
            "Landlord delivers the space in its present condition and has no duty to improve it for Tenant.",
            "Tenant has looked over the Premises and accepts them as is, without any promise about their condition.",
        ),
    },
    "Base Rent": {
        "rent-monthly": (
            "Tenant shall pay rent in advance on the first day of each calendar month.",
            "Monthly installments of Base Rent fall due, ahead of time, on the first of every month.",
            "On or before the first day of every month Tenant must pay that month's rent to Landlord.",
        ),
        "no-setoff": (
            "Tenant shall pay all rent without holding back or deducting any sum for any reason.",
            "Rent is payable in full, and Tenant has no right to offset amounts it claims Landlord owes.",
            "No claim against Landlord lets Tenant reduce or withhold any payment of rent.",
        ),
        "late-fee": (
            "Any rent that is more than five days late carries a late charge of five percent of the sum due.",
            "If Tenant pays after the fifth of the month, it owes an added fee equal to 5% of the overdue amount.",
            "A payment received over five days past its due date is increased by a five percent late charge.",
        ),
    },
    "Security Deposit": {
        "deposit-apply": (
            "Landlord may draw on the deposit to cover rent or repairs that Tenant failed to pay.",
            "If Tenant owes money under this Lease, Landlord can use the Security Deposit to pay it.",
            "The deposit may be applied by Landlord to cure any default of Tenant.",
        ),
        "deposit-refill": (
            "When Landlord uses part of the deposit, Tenant shall restore it to the full amount within ten days.",
            "Tenant must top the Security Deposit back up within 10 days after Landlord has drawn on it.",
            "Within ten days of a demand, Tenant shall replace whatever Landlord has taken out of the deposit.",
        ),
    },
    "Use": {
        "office-only": (
            "Tenant shall use the Premises only for general office work and for nothing else.",
            "The space may be occupied solely as business offices, and no other use is allowed.",
            "Tenant must not use the Premises for any purpose other than that of an ordinary office.",
        ),
        "no-nuisance": (
            "Tenant shall not make noise or smells that disturb the other tenants of the Building.",
            "Nothing may be done in the Premises that annoys or interferes with other occupants of the Building.",
            "Tenant must not cause a nuisance to any other person who rents space in the Building.",
        ),
        "obey-law": (
            "Tenant shall obey every law and order of a public body that applies to its use of the Premises.",
            "In its occupancy Tenant must comply with all statutes, codes and regulations in force.",
            "Tenant, at its own cost, shall meet all legal requirements that apply to how it uses the space.",
        ),
    },
    "Utilities": {
        "hours-heat": (
            "Landlord shall heat and cool the Premises during Business Hours on working days.",
            "Air conditioning and heating will be furnished by Landlord on weekdays while the Building is open.",
            "On business days, during normal hours, Landlord must keep the space at a comfortable temperature.",
        ),
        "after-hours": (
            "Tenant shall pay Landlord's hourly charge for cooling that it asks for outside Business Hours.",
            "If Tenant wants heating or air conditioning at night or on weekends, it pays for each extra hour.",
            "After-hours air conditioning is available on request and is billed to Tenant by the hour.",
        ),
        "outage": (
            "Landlord is not liable when power, water or another service stops for reasons it cannot control.",
            "An interruption of utilities outside Landlord's control gives Tenant no claim for damages.",
            "Landlord shall not be responsible to Tenant for a failure of building services beyond its control.",
        ),
    },
    "Repairs": {
        "tenant-interior": (
            "Tenant shall keep the inside of the Premises in good order and repair at its own cost.",
            "All interior maintenance of the space is to be done and paid for by Tenant.",
            "Tenant must, at its expense, maintain the interior of its offices in sound condition.",
        ),
        "landlord-structure": (
            "Landlord shall keep the roof, the outer walls and the frame of the Building in repair.",
            "Structural parts of the Building, including its roof and foundation, are maintained by Landlord.",
            "It is Landlord's duty to repair the structure, the exterior walls and the roof.",
        ),
    },
    "Alterations": {
        "consent-works": (
            "Tenant shall not alter the Premises unless Landlord has agreed in writing first.",
            "No improvements or changes to the space may be made without Landlord's prior written consent.",
            "Before making any alteration, Tenant must obtain Landlord's approval in writing.",
        ),
        "liens": (
            "Tenant shall have any builder's lien on the Building removed within ten days.",
            "If a contractor of Tenant files a lien against the property, Tenant must discharge it in 10 days.",
            "Tenant shall keep the Building free of liens from its works and clear any that is filed within ten days.",
        ),
        "remove-works": (
            "At the end of the Term Tenant shall take out the alterations that Landlord tells it to remove.",
            "On Landlord's request, Tenant must remove its improvements when the Lease ends and mend the damage.",
            "Landlord may require Tenant to undo any changes it made to the space before it leaves.",
        ),
    },
    "Insurance": {
        "liability": (
            "Tenant shall carry liability insurance of at least two million dollars for each event.",
            "Throughout the Term, Tenant must hold a commercial general liability policy of $2,000,000 per occurrence.",
            "Tenant shall maintain public liability cover with a limit of no less than two million dollars.",
        ),
        "certificate": (
            "Tenant shall hand Landlord a certificate of its insurance before it moves in.",
            "Proof that the required policies are in force must be given to Landlord prior to occupancy.",
            "Before taking possession, Tenant must deliver evidence of insurance to Landlord.",
        ),
        "waive-subrogation": (
            "Each party gives up claims against the other for loss that its own property insurance covers.",
            "Landlord and Tenant waive all rights of recovery, including by their insurers, for insured damage.",
            "To the extent a loss is paid by insurance, neither party may seek it from the other.",
        ),
    },
    "Indemnity": {
        "indemnify": (
            "Tenant shall defend Landlord and hold it harmless from claims that arise from Tenant's use of the space.",
            "Tenant must indemnify Landlord against any loss or suit caused by Tenant's activities in the Premises.",
            "If someone sues Landlord over what Tenant does in the Premises, Tenant shall bear the cost.",
        ),
    },
    "Assignment": {
        "assign-consent": (
            "Tenant shall not assign this Lease or sublet any part of the space without Landlord's consent.",
            "Any sublease or transfer of this Lease requires the prior approval of Landlord.",
            "Without Landlord's permission, Tenant may neither hand over the Lease nor let others occupy the Premises.",
        ),
        "share-profit": (
            "Tenant shall pay Landlord half of any profit it makes from a sublease.",
            "Fifty percent of the rent Tenant receives from a subtenant above its own rent belongs to Landlord.",
            "If subletting earns Tenant more than it pays under this Lease, it must share the excess equally with Landlord.",
        ),
    },
    "Entry": {
        "enter-notice": (
            "Landlord may enter the Premises on one day of notice to inspect them or make repairs.",
            "After giving 24 hours notice, Landlord has the right to come in to check or fix the space.",
            "Tenant shall let Landlord in for inspections and repairs when told a day ahead.",
        ),
        "show-space": (
            "During the last six months of the Term, Landlord may show the Premises to people who might rent them.",
            "Tenant must allow Landlord to bring prospective tenants through the space in the final six months.",
            "In the half year before the Lease ends, Landlord can tour the Premises with possible new tenants.",
        ),
    },
    "Casualty": {
        "fire-abate": (
            "If fire makes part of the Premises unusable, the rent falls in proportion until it is repaired.",
            "Rent abates for any space that cannot be used because of a casualty, until Landlord restores it.",
            "While damage by fire keeps Tenant from using the space, Tenant owes proportionately less rent.",
        ),
        "fire-end": (
            "Either party may end this Lease if the damage cannot be repaired within one hundred eighty days.",
            "Should rebuilding after a casualty take over 180 days, Landlord or Tenant can terminate.",
            "If repairs would need more than one hundred eighty days, this Lease may be cancelled by either side.",
        ),
    },
    "Default": {
        "rent-default": (
            "Tenant is in default when rent stays unpaid for five days after Landlord gives written notice.",
            "Failure to pay rent within five days of a written notice from Landlord is an event of default.",
            "It is a default if Tenant does not pay what is owed within 5 days after being told in writing.",
        ),
        "other-default": (
            "Tenant has thirty days after written notice to cure any breach other than a failure to pay.",
            "A non-monetary breach becomes a default if it is not remedied within 30 days of notice.",
            "For failures that do not involve money, Tenant gets thirty days from notice to put things right.",
        ),
        "retake": (
            "After a default Landlord may end this Lease and take the Premises back.",
            "Upon a default by Tenant, Landlord can terminate and re-enter the space.",
            "If Tenant defaults, Landlord has the right to cancel the Lease and recover possession.",
        ),
    },
    "Holding Over": {
        "holdover": (
            "A Tenant who stays past the Term owes one and a half times the last monthly rent.",
            "If Tenant remains after the Lease expires, rent rises to 150% of the former rate.",
            "For each month Tenant holds over, it shall pay one hundred fifty percent of the rent then in force.",
        ),
    },
    "Parking": {
        "parking": (
            "Tenant may use three parking places for every thousand square feet it rents.",
            "Landlord gives Tenant the use of parking at a ratio of 3 spaces per 1,000 square feet.",
            "Parking is provided to Tenant at three stalls for each one thousand square feet of the Premises.",
        ),
    },
    "Signs": {
        "sign-consent": (
            "Tenant shall put up no sign that can be seen from outside unless Landlord agrees.",
            "Exterior signs, or signs visible outside the Premises, need Landlord's prior approval.",
            "Without Landlord's consent Tenant may not display any lettering that is visible from the exterior.",
        ),
        "directory": (
            "Landlord shall list Tenant's name on the directory in the lobby.",
            "Tenant will be given a line on the lobby directory board at Landlord's cost.",
            "Landlord must show the name of Tenant on the Building's directory.",
        ),
    },
    "Estoppel": {
        "estoppel": (
            "Tenant shall sign a statement about the state of this Lease within ten days of being asked.",
            "Within ten days after a request, Tenant must deliver an estoppel certificate to Landlord.",
            "On ten days of notice Tenant shall confirm in writing that the Lease is in force and unmodified.",
        ),
        "subordinate": (
            "This Lease ranks behind any mortgage on the Building, now or later.",
            "Tenant's rights are subordinate to every present and future mortgage of the property.",
            "Any lender's mortgage on the Building takes priority over this Lease.",
        ),
    },
    "Relocation": {
        "relocate": (
            "Landlord may move Tenant to a similar space in the Building on sixty days of notice.",
            "On 60 days written notice, Landlord can relocate Tenant to comparable premises in the Building.",
            "Tenant shall move to other offices of like size in the Building if Landlord gives sixty days of notice.",
        ),
    },
    "Hazardous Materials": {
        "hazard": (
            "Tenant shall not bring dangerous substances into the Premises, except small amounts of office supplies.",
            "No hazardous materials may be kept in the space other than ordinary cleaning and office products.",
            "Apart from customary office supplies, Tenant must not store or release any toxic substance in the Building.",
        ),
    },
    "Notices": {
        "notice-courier": (
            "Notices go by courier or certified mail to the addresses on the first page.",
            "Any notice must be in writing and sent by certified mail or overnight courier to the stated address.",
            "A notice under this Lease is valid only if delivered by courier or registered post to the listed address.",
        ),
    },
    "Brokers": {
        "brokers": (
            "Each party states that it has dealt with no broker other than the ones named above.",
            "Landlord and Tenant each represent that no agent except those listed was involved in this Lease.",
            "Neither side has used a broker who could claim a commission, apart from the brokers identified here.",
        ),
    },
}  # fmt: skip

ODD: dict[str, tuple[str, str]] = {
    "volts": ("Utilities", "Tenant shall connect only devices of 120 volts, and only to the outlets that exist today."),
    "piano": ("Use", "Tenant shall keep the lobby piano in tune and have it played for one hour each Friday at noon."),
    "bees": ("Repairs", "Tenant shall look after the two beehives on the roof and give Landlord half of the honey."),
    "beige": ("Alterations", "Every wall that faces a corridor must stay the shade of beige kept in Landlord's safe."),
    "elevator": ("Entry", "Tenant's staff shall not ride the elevator down between the second floor and the lobby."),
    "flags": ("Signs", "Tenant shall take in the flag on the north mast at sunset and fold it in the manner shown."),
    "popcorn": ("Hazardous Materials", "No popcorn may be heated in the Premises before four in the afternoon."),
    "clock": ("Notices", "A notice is void if it was signed while the clock in the Building's tower was stopped."),
    "chess": ("Default", "A dispute over less than one hundred dollars is settled by a game of chess between officers."),
    "geese": ("Parking", "Tenant shall give way to geese in the garage and report each nest to Landlord within an hour."),
    "whistle": ("Default", "Tenant may cure a late payment only by whistling the anthem of the state at the front desk."),
    "umbrella": ("Entry", "Landlord shall lend each visitor of Tenant a green umbrella whenever rain falls on the north door."),
}  # fmt: skip
FILLER = (
    "In this Lease the word {} means the part of the Building that the plan of Tenant {} shows in color {}.",
    "The number {} on the plan stands for the room that Tenant calls {} for short, as in lease {}.",
    "The heading above this clause and the note {} beside it, signed {} on sheet {}, are only there to help Tenant and other readers.",
    "The parties wrote this clause in the {} office of {} after {} meetings, which this Lease does not describe further.",
)
"""Sentences that demand nothing. Each lease fills in its own words, because two leases are never typed alike."""

LABELS = {
    "measure": ("tenant", "must not", "ask for the space to be measured again"),
    "as-is": ("tenant", "must", "take the premises in their present condition"),
    "rent-monthly": ("tenant", "must", "pay rent in advance each month"),
    "no-setoff": ("tenant", "must not", "hold back or offset rent"),
    "late-fee": ("tenant", "must", "pay a late charge on overdue rent"),
    "deposit-apply": ("landlord", "may", "use the deposit for what tenant owes"),
    "deposit-refill": ("tenant", "must", "refill the deposit after landlord uses it"),
    "office-only": ("tenant", "must", "use the premises only as an office"),
    "no-nuisance": ("tenant", "must not", "disturb other occupants of the building"),
    "obey-law": ("tenant", "must", "obey the laws on its use of the premises"),
    "hours-heat": ("landlord", "must", "heat and cool the premises during business hours"),
    "after-hours": ("tenant", "must", "pay for heating and cooling outside business hours"),
    "outage": ("landlord", "states", "is not liable for a failure of services"),
    "tenant-interior": ("tenant", "must", "keep the interior in repair"),
    "landlord-structure": ("landlord", "must", "repair the roof and the structure"),
    "consent-works": ("tenant", "must", "get written consent before altering the premises"),
    "liens": ("tenant", "must", "remove liens of its builders"),
    "remove-works": ("tenant", "must", "remove its alterations at the end if asked"),
    "liability": ("tenant", "must", "carry liability insurance"),
    "certificate": ("tenant", "must", "show proof of insurance before moving in"),
    "waive-subrogation": ("both", "must", "waive claims for loss that insurance covers"),
    "indemnify": ("tenant", "must", "hold landlord harmless from claims over its use"),
    "assign-consent": ("tenant", "must", "get consent before assigning or subletting"),
    "share-profit": ("tenant", "must", "share the profit of a sublease with landlord"),
    "enter-notice": ("landlord", "may", "enter for inspection or repairs after notice"),
    "show-space": ("landlord", "may", "show the premises to new tenants near the end"),
    "fire-abate": ("tenant", "may", "pay less rent while damage keeps space unusable"),
    "fire-end": ("both", "may", "end the lease if repairs take too long"),
    "rent-default": ("tenant", "states", "is in default when rent stays unpaid after notice"),
    "other-default": ("tenant", "may", "cure other breaches within a time after notice"),
    "retake": ("landlord", "may", "end the lease and retake the premises after default"),
    "holdover": ("tenant", "must", "pay higher rent when it stays past the term"),
    "parking": ("tenant", "may", "use parking spaces in proportion to its area"),
    "sign-consent": ("tenant", "must", "get consent for signs seen from outside"),
    "directory": ("landlord", "must", "list tenant on the lobby directory"),
    "estoppel": ("tenant", "must", "confirm the state of the lease when asked"),
    "subordinate": ("tenant", "states", "ranks behind every mortgage on the building"),
    "relocate": ("landlord", "may", "move tenant to a similar space after notice"),
    "hazard": ("tenant", "must not", "bring in dangerous substances"),
    "notice-courier": ("both", "must", "send notices by courier or certified mail"),
    "brokers": ("both", "states", "have used no other broker"),
    "volts": ("tenant", "must", "connect only devices of a given voltage"),
    "piano": ("tenant", "must", "keep a piano tuned and have it played weekly"),
    "bees": ("tenant", "must", "look after beehives and share the honey"),
    "beige": ("tenant", "must", "keep corridor walls in one secret shade"),
    "elevator": ("tenant", "must not", "ride the elevator down one floor"),
    "flags": ("tenant", "must", "take in and fold a flag at sunset"),
    "popcorn": ("tenant", "must not", "heat popcorn before the afternoon"),
    "clock": ("both", "states", "notices are void while a clock is stopped"),
    "chess": ("both", "must", "settle small disputes by a game of chess"),
    "geese": ("tenant", "must", "give way to geese and report nests"),
    "whistle": ("tenant", "must", "whistle an anthem to cure a late payment"),
    "umbrella": ("landlord", "must", "lend visitors an umbrella when it rains"),
}
"""What a careful person writes for each demand. Written by hand, by whoever wrote the sentences: no model labelled these."""


LEAD_IN = (
    "These papers are attached to this Lease and belong to it:",
    "The exhibits named here are a part of this Lease.",
    "Attached to this Lease are the following:",
)
PAPERS = ("Floor Plan", "Building Rules", "Parking Map", "Form of Estoppel Certificate", "Work Letter")
ENDINGS = (
    "<p>IN WITNESS WHEREOF, the parties have signed.</p>",
    "<p>EXECUTED as of the day named above.</p><p>By: ____</p>",
    "<p>LANDLORD:</p><p>By: ____</p><p>TENANT:</p><p>By: ____</p>",
)
LOOSE = (
    "Tenant shall obey the rules in Exhibit A, which is attached.",
    "The attached list is a part of this Lease.",
    "Both parties have read every paper that goes with this Lease.",
    "Part of this Lease are:",
    "Both parties have also read:",
)
"""Words in front of the name of an exhibit that may lead in a list of papers or not."""
HEADS = (("EXHIBIT A",), ("EXHIBIT A", "HOUSE RULES"), ("Exhibit A - House Rules",), ("GUARANTY OF LEASE",), ("Work Letter",), ("EXHIBIT A", "FLOOR PLAN", "EXHIBIT B", "HOUSE RULES"))
"""What stands above a real exhibit."""
THINGS = ("bicycle", "ladder", "cart", "sofa", "drum", "kite")
PLACES = ("hall", "lobby", "garage", "stairwell", "loading dock")
TITLED = {
    "Premises": ("Which premises Landlord leases to Tenant.", "The premises that are leased", "Tenant shall take the Premises named below."),
    "Use": ("Use of the premises by tenant.", "How Tenant May Use the Premises", "Tenant shall use the Premises with care."),
}
"""Clauses that the judge goes by. Their short lines name the premises or the use, so that it can find the parts below."""


@dataclass(frozen=True)
class MadeUp:
    page: str
    truth: dict[str, str]
    """Sentence -> demand key, for every sentence of this lease. No key: it is not counted as a demand."""
    where: dict[str, str]
    """Sentence -> the number of its clause."""
    outside: tuple[str, ...] = ()
    """Sentences of an exhibit, which belong to no clause."""


def _fragment(dice: random.Random) -> str:
    """A demand in few words, as it can stand above numbered parts, without a word of duty."""
    thing, place = dice.choice(THINGS), dice.choice(PLACES)
    return dice.choice(
        (f"No {thing} in the {place}.", f"{thing.title()}s prohibited.", f"Tenant to sweep the {place}", f"Every {thing} due back by nightfall:", f"No {thing}s.")
    )


def _exhibit(dice: random.Random) -> tuple[str, ...]:
    """The sentences of a real exhibit."""
    return tuple(f"Nobody shall leave a {thing} in the {dice.choice(PLACES)} of the Building at any hour." for thing in dice.sample(THINGS, 2))


def _papers(dice: random.Random) -> list[str]:
    """One to four lines that each name a paper behind the lease."""
    kind = dice.choice(("Exhibit", "Schedule", "Annex", "Attachment"))
    names = dice.sample(PAPERS, dice.randint(1, 4))
    return [f"{kind} {'ABCD'[at] if kind == 'Exhibit' else at + 1}{dice.choice((' - ', ': '))}{name}" for at, name in enumerate(names)]


def pile(size: int = 10, seed: int | str = 11, hidden: int = 10, bare_end: bool = False) -> list[MadeUp]:
    """`size` leases. Each has about 72 percent of the ordinary demands; each of the hidden odd ones is in one lease.

    About a quarter are laid out in articles, and about half begin with their contents. Some clauses have a short
    sentence or a few words where others have a title, right above numbered parts. In half of the leases the last clause
    lists the exhibits and then goes on, and behind the signatures of half of them stands an exhibit. Neither with `bare_end`.
    """
    dice = random.Random(f"varied {seed}")
    odd = dice.sample(list(ODD), hidden)
    homes = {key: at % size for at, key in enumerate(odd)}
    with_papers = dice.sample(range(size), 0 if bare_end else (size + 1) // 2)
    leases = []
    for at in range(size):
        truth: dict[str, str] = {}
        where: dict[str, str] = {}
        page = ["<html><body><p>OFFICE LEASE</p>", f"<p>This Lease is made between Example {at} Holdings, as Landlord, and Sample {at} Co., as Tenant.</p>"]
        topics = list(ORDINARY.items())
        middle = topics[2:]
        dice.shuffle(middle)
        topics = topics[:2] + middle
        articles = dice.random() < 0.25
        if dice.random() < 0.5:
            page += [f"<p>{number}. {topic} . . . . {number + 2}</p>" for number, (topic, _) in enumerate(topics, 1)]
        for number, (topic, demands) in enumerate(topics, 1):
            keys = [key for key in demands if dice.random() < 0.72] or [dice.choice(list(demands))]
            sentences = {demands[key][dice.randrange(3)]: key for key in keys}
            sentences |= {ODD[key][1]: key for key, home in homes.items() if home == at and ODD[key][0] == topic}
            if number == 1:
                sentences[f"Landlord leases to Tenant the office space on floor {dice.randint(2, 40)} of the Building."] = ""
            for line in dice.choices(FILLER, k=6):
                name = "".join(dice.choices("bdfglmnprst", k=4))
                sentences[line.format(name.title(), "".join(dice.choices("aeioubdgk", k=6)).title(), dice.randint(100, 999))] = ""
            order = list(sentences)
            dice.shuffle(order)
            truth |= sentences
            short = TITLED.get(topic) or [sentence for sentence in order if len(sentence) < 88]
            if short and dice.random() < 0.4:
                above = dice.choice(short)
                if topic in TITLED:
                    truth[above] = ""
                elif dice.random() < 0.3 and (few := _fragment(dice)) not in truth:
                    above, truth[few] = few, ""
                else:
                    order.remove(above)
                ways = ("<p>ARTICLE {}</p><p>{}</p>",) if articles else ("<p>{}. {}</p>", "<p><b>{}.</b></p><p>{}</p>")
                page.append(dice.choice(ways).format(number, above))
                cut = dice.randint(1, len(order) - 2)
                where |= {above: str(number)} | dict.fromkeys(order[:cut], f"{number}.1")
                page.append(f"<p>{number}.1 {' '.join(order[:cut])}</p>")
                start, order = f"{number}.2 ", order[cut:]
            elif articles:
                page.append(f"<p>ARTICLE {number}</p><p>{topic.upper()}</p>")
                start = f"{number}.1 {topic}. "
            else:
                start = f"<b>{number}. {topic}</b>. "
            own = start.strip("<b>").split()[0].rstrip(".")
            where |= dict.fromkeys(order, own)
            behind = ""
            if number == len(topics) and at in with_papers:
                listed = [dice.choice(LEAD_IN), *_papers(dice)]
                truth |= dict.fromkeys(listed, "")
                where |= dict.fromkeys(listed, own)
                cut = dice.randint(1, len(order) - 1)
                behind = "".join(f"<p>{line}</p>" for line in (*listed, " ".join(order[cut:])))
                order = order[:cut]
            page.append(f"<p>{start}{' '.join(order)}</p>{behind}")
        page.append(dice.choice(ENDINGS))
        outside = _exhibit(dice) if not bare_end and dice.random() < 0.5 else ()
        page += [f"<p>{line}</p>" for line in (*dice.choice(HEADS), *outside)] if outside else []
        page.append("</body></html>")
        leases.append(MadeUp("\n".join(page), truth, where, outside))
    return leases


def cut_off(seed: int) -> str:
    """The page of one more lease that breaks off somewhere in its last fifth, before anybody has signed."""
    page = pile(1, f"cut off {seed}", 0)[0].page
    signed = max(page.index(ending) for ending in ENDINGS if ending in page)
    return page[: int(signed * random.Random(f"cut off {seed}").uniform(0.8, 0.98))]


def unclear(seed: int) -> MadeUp:
    """One more lease, where the name of an exhibit in front of the signatures belongs to the last clause, stands above a
    real exhibit, or both. Some have no signatures. It has to be split right, or doubted.
    """
    dice = random.Random(f"unclear {seed}")
    base = pile(1, f"unclear {seed}", 0, bare_end=True)[0]
    ending = next(ending for ending in ENDINGS if ending in base.page)
    front = base.page[: base.page.index(ending)]
    last = list(base.where.values())[-1]
    kind = dice.choice(("exhibit", "list", "list and exhibit"))
    inside, lines, outside = [dice.choice(LOOSE)], [], ()
    if kind != "exhibit":
        inside = [dice.choice(LOOSE + LEAD_IN), *_papers(dice)]
        few = next(one for one in iter(lambda: _fragment(dice), None) if one not in base.truth)
        behind = [f"The keys of the {dice.choice(PLACES)} are with the {dice.choice(THINGS)} maker.", few]
        inside += dice.sample(behind, dice.randint(1, 2))
    if kind != "list":
        # Behind a colon "Exhibit A - House Rules" would be an entry of the list for any reader.
        heads = [head for head in HEADS if "Rules" not in head[0] or (kind == "exhibit" and not inside[0].endswith(":"))]
        outside = _exhibit(dice)
        lines += [*dice.choice(heads), *outside]
    if dice.random() < 0.3:
        rules = [f"{n}. Nobody shall park a {thing} in front of the Building at any hour of the day." for n, thing in enumerate(THINGS, 1)]
        ending = "".join(f"<p>{line}</p>" for line in ("EXHIBIT A", *rules))
    page = f"{front}{''.join(f'<p>{line}</p>' for line in (*inside, *lines))}{ending}</body></html>"
    return MadeUp(page, base.truth | dict.fromkeys(inside, ""), base.where | dict.fromkeys(inside, last), outside)
