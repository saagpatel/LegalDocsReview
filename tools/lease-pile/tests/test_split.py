import time
import unittest

from lease_pile.clean import paragraphs
from lease_pile import split as splitting
from lease_pile.split import Clause
from tests.made_up import RULES, lease

STYLES = ("plain", "article", "table")
LONG = "Tenant shall keep the interior in good order and mend whatever it breaks at its own cost."


def split(lines: list[str]) -> list[Clause]:
    return splitting.split(lines).clauses


def numbers(lines: list[str]) -> list[tuple[str, str]]:
    return [(c.number, c.heading) for c in split(lines)]


class Splitting(unittest.TestCase):
    def test_every_boundary_in_sixty_leases(self) -> None:
        for seed in range(60):
            page, truth = lease(seed, STYLES[seed % 3], dots=seed % 2 == 0)
            got = [(number, heading.lower()) for number, heading in numbers(paragraphs(page))]
            self.assertEqual(got, [(number, heading.lower()) for number, heading in truth], f"lease {seed}")

    def test_signatures_and_exhibits_belong_to_no_clause(self) -> None:
        for style in STYLES:
            last = split(paragraphs(lease(5, style)[0]))[-1].text
            self.assertNotIn("WITNESS", last)
            self.assertNotIn(RULES, last)
            self.assertNotIn("Quiet Hall", last)

    def test_an_exhibit_named_early_does_not_end_the_lease(self) -> None:
        lines = [f"1. Premises. {LONG}", "Exhibit A - Floor Plan", *(f"{n}. Use. {LONG}" for n in range(2, 21)), "Exhibit B", f"21. Hall. {LONG}"]
        clauses = split(lines)
        self.assertEqual([c.number for c in clauses], [str(n) for n in range(1, 22)])
        self.assertTrue(clauses[-1].text.endswith(LONG))

    def test_the_text_of_a_clause_is_the_text_of_the_lease(self) -> None:
        lines = paragraphs(lease(8, "article")[0])
        whole = "\n".join(lines)
        clauses = split(lines)
        for clause, following in zip(clauses, [*clauses[1:], None], strict=True):
            self.assertEqual(whole[clause.start : clause.end], clause.text)
            if following:
                between = whole[clause.end : following.start]
                self.assertRegex(between, r"^\s*(ARTICLE \d+\n[A-Z ]+\n)?$", "only a bare heading may be left out")

    def test_lists_and_cross_references_open_nothing(self) -> None:
        lines = [
            f"1. Use. {LONG}", "1. first item of a list inside the clause", "2. second item, still inside the clause,",
            f"Section 14 of this Lease applies. {LONG}", f"2. Repairs. {LONG}", f"ARTICLE IV. Entry. {LONG}",
        ]  # fmt: skip
        self.assertEqual(numbers(lines), [("1", "Use"), ("2", "Repairs"), ("IV", "Entry")])

    def test_short_clauses_stay_and_bare_headings_go(self) -> None:
        lines = ["ARTICLE 1", "USE", f"1.01 Offices. {LONG}", "2. Broker. None.", "3. Reserved.", f"4. Signs. {LONG}"]
        self.assertEqual([n for n, _ in numbers(lines)], ["1.01", "2", "3", "4"])

    def test_the_contents_are_not_the_clauses(self) -> None:
        body = [f"1. Term. {LONG}", "2. Premises: Suite 200", f"3. Use. {LONG}"]
        self.assertEqual([n for n, _ in numbers(body)], ["1", "2", "3"], "a number at the end of a line is no contents")
        untitled = [f"{n}. {LONG}" for n in (1, 2, 3)]
        for contents in (["1. Term 3", "2. Premises 3", "3. Use 9"], ["1. Term . . . . 3", "2. Premises", "3. Use"]):
            for clauses in (body, untitled):
                lines = [*contents, *clauses]
                self.assertEqual("\n".join(lines).index(clauses[0]), split(lines)[0].start)

    def test_steps_that_are_too_large_are_not_headings(self) -> None:
        self.assertEqual([n for n, _ in numbers([f"1. Use. {LONG}", f"5. Rent. {LONG}"])], ["1"])
        self.assertEqual([n for n, _ in numbers([f"1. Use. {LONG}", f"4. Rent. {LONG}"])], ["1", "4"])
        self.assertEqual(numbers([f"7. Rent. {LONG}"]), [], "a lease starts at 1")
        self.assertEqual([n for n, _ in numbers([f"1.1 Use. {LONG}", f"1.4 Rent. {LONG}", f"1.9 Term. {LONG}"])], ["1.1", "1.4"])
        self.assertEqual([n for n, _ in numbers([f"1. Use. {LONG}", f"2.7 Rent. {LONG}"])], ["1"])

    def test_nothing_comes_from_a_text_without_numbers(self) -> None:
        self.assertEqual(split(["OFFICE LEASE", LONG]), [])
        self.assertEqual(split([]), [])



def topic(n: int) -> str:
    return f"Topic {chr(65 + n // 26)}{chr(65 + n % 26)}"


def body(numbers: range, words: str = LONG) -> list[str]:
    return [f"{n}. {topic(n)}. {words}" for n in numbers]


SIGNED = "IN WITNESS WHEREOF, the parties have signed."
HOUSE = "Nobody shall leave a bicycle, a cart or a box in the halls, on the stairs or in front of the elevators of the Building."


class WhereTheLeaseEnds(unittest.TestCase):
    def only_the_lease(self, lines: list[str], last: int = 22) -> None:
        clauses = split(lines)
        self.assertEqual([c.number for c in clauses], [str(n) for n in range(1, last + 1)])
        self.assertEqual([c.heading for c in clauses], [topic(n) for n in range(1, last + 1)])
        self.assertNotIn("bicycle", clauses[-1].text)

    def test_an_exhibit_line_inside_the_lease_does_not_end_it(self) -> None:
        for line in (
            "Exhibit A - Floor Plan", "Schedule 1", "Schedule of Base Rent", "Rider to Lease",
            "Signatures may be sent by electronic mail.", "Exhibit B, the Work Letter, is part of this Lease.",
        ):  # fmt: skip
            for after in (3, 16):
                lines = [*body(range(1, after + 1)), line, *body(range(after + 1, 23)), SIGNED, "Exhibit C", *body(range(1, 41), HOUSE)]
                with self.subTest(line=line, after=after):
                    self.only_the_lease(lines)

    def test_exhibits_behind_the_lease_stay_out(self) -> None:
        for heading in (
            SIGNED, "EXECUTED by Landlord and Tenant.", "RULES AND REGULATIONS", "Building Rules & Regulations", "Signature Page to Lease",
            "SIGNATURES", "Exhibit C", 'EXHIBIT "C-1" - House Rules', "WORK LETTER", "Guaranty of Lease", "Schedule 2", "Annex IV", "Appendix A", "Rider 1", "Attachment B: Rules",
        ):  # fmt: skip
            with self.subTest(heading=heading):
                self.only_the_lease([*body(range(1, 23)), heading, *body(range(1, 41), HOUSE)])

    def test_signatures_without_any_words_in_front(self) -> None:
        self.only_the_lease([*body(range(1, 23)), "LANDLORD:", "SAMPLE HOLDINGS", "By: ____", "Name:", *body(range(1, 9), HOUSE)])
        notices = [*body(range(1, 22)), f"22. {topic(22)}. To these addresses:", "Landlord:", "1 Main Street", "Tenant:", "2 Main Street"]
        self.assertTrue(split(notices)[-1].text.endswith("2 Main Street"), "an address is no signature")

    def test_a_short_lease_is_not_replaced_by_its_rules(self) -> None:
        self.only_the_lease([*body(range(1, 15)), SIGNED, "Exhibit C", *body(range(1, 41), HOUSE)], last=14)
        self.assertEqual(split(["The parties agree.", SIGNED, "Exhibit C", *body(range(1, 41), HOUSE)]), [])

    def test_a_signed_page_in_front_does_not_end_the_lease(self) -> None:
        self.only_the_lease(["LEASE", SIGNED, "By: ____", *body(range(1, 23)), SIGNED, "Exhibit C", *body(range(1, 41), HOUSE)])

    def test_a_list_in_an_exhibit_does_not_let_its_rules_in(self) -> None:
        rules = body(range(1, 41), HOUSE)
        self.only_the_lease([*body(range(1, 23)), "Exhibit C", *rules[:5], "1. first", "2. second", *rules[5:]])

    def test_a_clause_can_be_called_signatures(self) -> None:
        lines = [*body(range(1, 6)), "ARTICLE 6", "SIGNATURES", LONG, "7. Rider.", LONG]
        self.assertEqual([c.number for c in split(lines)], ["1", "2", "3", "4", "5", "6", "7"])
        self.assertIn(LONG, split(lines[:-2])[-1].text)


class Lists(unittest.TestCase):
    def test_a_list_with_titles_does_not_replace_the_clauses(self) -> None:
        for clause, items in ((1, 2), (2, 2), (6, 6), (6, 3), (9, 5)):
            points = [f"{n}. Point {topic(n)[-1]}. {LONG}" for n in range(1, items + 1)]
            lines = [*body(range(1, clause + 1)), *points, *body(range(clause + 1, 23))]
            with self.subTest(clause=clause, items=items):
                got = split(lines)
                self.assertEqual([c.heading for c in got], [topic(n) for n in range(1, 23)])
                self.assertIn(f"Point {topic(items)[-1]}", got[clause - 1].text)

    def test_a_longer_list_further_on_changes_nothing(self) -> None:
        def points(count: int) -> list[str]:
            return [f"{n}. Point {topic(n)[-1]}. {LONG}" for n in range(1, count + 1)]

        lines = [*body(range(1, 7)), *points(6), *body(range(7, 10)), *points(8), *body(range(10, 23))]
        self.assertEqual([c.heading for c in split(lines)], [topic(n) for n in range(1, 23)])

    def test_a_list_is_over_once_the_lease_goes_on(self) -> None:
        items = [f"{n}. item" for n in range(1, 6)]
        lines = [*body(range(1, 3)), *items, *body(range(3, 5)), *body(range(6, 9))]
        self.assertEqual([c.number for c in split(lines)], ["1", "2", "3", "4", "6", "7", "8"])

    def test_a_numbered_summary_in_front_is_not_the_lease(self) -> None:
        for items, clauses in ((3, 30), (6, 30), (8, 22), (12, 22), (12, 30), (15, 34), (20, 25), (25, 30)):
            summary = [f"{n}. Item {n}: Suite {n}00" for n in range(1, items + 1)]
            with self.subTest(items=items, clauses=clauses):
                got = split([*summary, *body(range(1, clauses + 1))])
                self.assertEqual([c.heading for c in got], [topic(n) for n in range(1, clauses + 1)])

    def test_a_summary_with_lines_in_between_is_not_the_lease(self) -> None:
        summary = [line for n in range(1, 13) for line in (f"{n}. Item {topic(n)[-1]}. Suite {n}00", "as shown on the plan")]
        self.assertEqual([c.heading for c in split([*summary, *body(range(1, 31))])], [topic(n) for n in range(1, 31)])

    def test_a_lease_may_begin_with_short_clauses(self) -> None:
        points = ["1. in writing,", "2. ten days before,", "3. with a plan,", "4. with a name,", "5. and with a date."]
        short = [f"{n}. {topic(n)}. None." for n in range(1, 6)]
        got = split([*short, *body(range(6, 7)), *points, *body(range(7, 23))])
        self.assertEqual([c.heading for c in got], [topic(n) for n in range(1, 23)])
        basics = [f"1.{n} {topic(n)}. Suite {n}." for n in range(1, 16)]
        parts = [f"{a}.{b} {topic(b)}. {LONG}" for a in range(2, 14) for b in range(1, 9)]
        at = next(i for i, line in enumerate(parts) if line.startswith("4.3 ")) + 1
        self.assertEqual([c.number for c in split(["ARTICLE 1", "BASIC PROVISIONS", *basics, *parts[:at], *points[:3], *parts[at:]])], [line.split()[0] for line in basics + parts])

    def test_long_contents_with_many_parts_are_not_the_lease(self) -> None:
        parts = [(a, b) for a in range(1, 9) for b in range(1, 26)]
        contents = [f"{a}.{b} Part 3" for a, b in parts]
        got = split([*contents, *(f"{a}.{b} Grant. {LONG}" for a, b in parts)])
        self.assertEqual(len(got), 200)
        self.assertTrue(all(LONG in c.text for c in got))

    def test_a_rent_is_not_a_clause(self) -> None:
        lines = [*body(range(1, 4)), "3.50", "Tenant pays that for each square foot.", *body(range(4, 8))]
        self.assertEqual([c.number for c in split(lines)], ["1", "2", "3", "4", "5", "6", "7"])

    def test_a_page_full_of_numbers_takes_no_minutes(self) -> None:
        began = time.monotonic()
        split([f"{n % 40 + 1}. Item." for n in range(20_000)])
        self.assertLess(time.monotonic() - began, 15)


class NothingGoesMissing(unittest.TestCase):
    def test_a_number_that_was_lost_leaves_a_doubt(self) -> None:
        for seventh in ("7.Repairs. ", "7 . Repairs. ", "Repairs. "):
            got = splitting.split([*body(range(1, 7)), seventh + LONG, *body(range(8, 23))])
            self.assertIn("a number is missing between 6 and 8", got.doubts, seventh)
        for lines, gap in ((["1.1", "1.2", "1.4"], "1.2 and 1.4"), (["1.1", "3.1"], "1.1 and 3.1"), (["1", "1.2"], "1 and 1.2")):
            got = splitting.split([f"{number} Use. {LONG}" if "." in number else f"{number}. Use. {LONG}" for number in lines])
            self.assertIn(f"a number is missing between {gap}", got.doubts)
        self.assertEqual(splitting.split([*sections([(1, 1), (1, 2), (2, 1), (3, 1)]), SIGNED]).doubts, [])

    def test_a_number_that_cannot_be_read_leaves_a_doubt(self) -> None:
        for lines, words in (
            ([*body(range(1, 9)), f"9.Miscellaneous. {LONG}"], "9.Miscellaneous"), ([*body(range(1, 8)), f"7A. Storage. {LONG}", *body(range(8, 23))], "7A. Storage"),
            ([*sections([(3, 1), (3, 2), (3, 3)]), f"3.4Repairs. {LONG}", *sections([(4, 1)])], "3.4Repairs"),
        ):  # fmt: skip
            lines = [f"1. {topic(1)}. {LONG}", f"2. {topic(2)}. {LONG}", *lines] if words[0] == "3" else lines
            self.assertIn(words, "; ".join(splitting.split(lines).doubts))
        self.assertEqual(splitting.split([*body(range(1, 9)), SIGNED, "9A. Hall. No carts."]).doubts, [], "behind the end of the lease it means nothing")

    def test_signatures_between_the_clauses_leave_a_doubt(self) -> None:
        for signed in ([SIGNED], ["LANDLORD", "ACME LLC", "By: ____"]):
            got = splitting.split([*body(range(1, 10)), *signed, "By: ____", "RIDER TO LEASE", *body(range(10, 13))])
            self.assertIn("signatures stand between the clauses", got.doubts)
        self.assertEqual(splitting.split([*body(range(1, 10)), "RIDER TO LEASE", *body(range(10, 13)), SIGNED]).doubts, [])

    def test_a_line_that_leads_in_the_parts_stays(self) -> None:
        got = split([f"1. Use. {LONG}", "2. RENT", "Tenant shall pay the following, without set-off:", f"2.1 Base. {LONG}", "3. TERM", f"3.1 Years. {LONG}"])
        self.assertEqual([c.number for c in got], ["1", "2", "2.1", "3.1"])
        self.assertIn("without set-off", got[1].text)

    def test_signatures_without_a_colon(self) -> None:
        for party in ("LANDLORD", "ACME LLC, Landlord", "Acme LLC, as Tenant:"):
            got = split([*body(range(1, 23)), party, "ACME LLC", "By: ____", "Note: bicycle"])
            self.assertTrue(got[-1].text.endswith(LONG), party)

    def test_a_list_in_the_last_section_of_an_article(self) -> None:
        points = [f"{n}. {HOUSE}" for n in (1, 2, 3)]
        lines = [*sections([(1, 1), (2, 1), (3, 1), (3, 2)]), *points, *sections([(4, 1), (5, 1)]), SIGNED]
        self.assertEqual(splitting.split(lines).doubts, [])


GOATS = "Tenant shall keep two goats on the roof."


class NothingBehindTheLastNumberGoesMissing(unittest.TestCase):
    def test_a_lease_that_is_cut_off_leaves_a_doubt(self) -> None:
        for seed in range(6):
            page = lease(seed, STYLES[seed % 3], dots=seed % 2 == 0)[0]
            signed = page.index("IN WITNESS")
            for part in (0.4, 0.6, 0.8, 0.95):
                got = splitting.split(paragraphs(page[: int(signed * part)]))
                with self.subTest(seed=seed, part=part):
                    self.assertIn("neither signatures nor an exhibit follow", "; ".join(got.doubts))
                    self.assertIn("the contents go on to 22", "; ".join(got.doubts))

    def test_contents_that_go_on_leave_a_doubt_even_when_signed(self) -> None:
        for contents, lines, doubted in (
            ([f"{n}. {topic(n)}" for n in range(1, 23)], body(range(1, 19)), True),
            ([f"{n}. {topic(n)}" for n in range(1, 23)], body(range(1, 23)), False),
            ([f"{n}. Item: Suite {n}00" for n in range(1, 9)], body(range(1, 23)), False),
            ([f"{n}. {topic(n)}" for n in range(1, 9)], sections([(a, b) for a in range(1, 9) for b in (1, 2)]), False),
            ([f"{a}.{b} {topic(b)}" for a in range(1, 9) for b in (1, 2)], sections([(a, b) for a in range(1, 9) for b in (1, 2)][:-1]), True),
            ([f"{a}.{b} {topic(b)}" for a in range(1, 9) for b in (1, 2)], body(range(1, 9)), False),
            ([*(f"{n}. {topic(n)}" for n in range(1, 9)), "25.50"], body(range(1, 9)), False),
        ):  # fmt: skip
            with self.subTest(contents=contents[-1], lines=lines[-1]):
                self.assertEqual("the contents go on" in "; ".join(splitting.split([*contents, *lines, SIGNED]).doubts), doubted)

    def test_a_lease_with_an_end_raises_no_doubt(self) -> None:
        for end in ([SIGNED], ["LANDLORD:", "SAMPLE HOLDINGS", "By: ____"], ["Exhibit C", *body(range(1, 9), HOUSE)], ["Exhibit C", "HOUSE RULES", *body(range(1, 9), HOUSE)]):
            self.assertEqual(splitting.split([*body(range(1, 23)), *end]).doubts, [], end[0])

    def test_text_behind_a_list_of_exhibits_stays_in_the_last_clause(self) -> None:
        papers = ["Exhibit A - Floor Plan", "Exhibit B - Rules", "Exhibit C: Work Letter"]
        for lead in ("Exhibits. These papers are attached to this Lease:", "Papers. The schedules named here are a part of this Lease."):
            for count in (1, 2, 3):
                got = splitting.split([*body(range(1, 22)), f"22. {lead}", *papers[:count], GOATS, SIGNED, "Exhibit A", *body(range(1, 9), HOUSE)])
                with self.subTest(lead=lead, count=count):
                    self.assertEqual(got.doubts, [])
                    self.assertTrue(got.clauses[-1].text.endswith(f"{papers[count - 1]}\n{GOATS}"))

    def test_text_that_may_belong_to_an_exhibit_leaves_a_doubt(self) -> None:
        led_in = "22. Exhibits. These papers are attached to this Lease:"
        plain = f"22. Hall. {LONG}"
        rules = body(range(1, 9), HOUSE)
        for lines in (
            [led_in, "Exhibit A - Floor Plan", GOATS],
            [led_in, "Exhibit A - Floor Plan"],
            [led_in, "Exhibit A - Floor Plan", "Tenant sh"],
            [plain, "Exhibit A - Floor Plan", GOATS],
            [plain, "Exhibit A - Floor Plan", GOATS, *rules],
            [plain, "GUARANTY OF LEASE", "Guarantor shall pay what Tenant owes.", SIGNED],
            [led_in, "Exhibit A - Guaranty", "EXHIBIT A", "Guarantor shall pay what Tenant owes.", SIGNED],
            [led_in, "Exhibit A - Guaranty", *["Guarantor shall pay what Tenant owes."] * 50, SIGNED],
            [led_in, "Exhibit A - Floor Plan", "1. with the parking places;", GOATS, SIGNED],
            [led_in, "Exhibit A - Floor Plan", "No dogs or cats", "EXHIBIT A", *rules],
            [led_in, "Exhibit A - Floor Plan", "Work Letter", GOATS, SIGNED],
            [led_in, "Exhibit A - Floor Plan", "HOUSE RULES", HOUSE, SIGNED],
            [led_in, "Exhibit A", HOUSE, SIGNED],
            [led_in, "EXHIBIT A", "HOUSE RULES", HOUSE, SIGNED],
            [plain, "Exhibit A - Floor Plan", "No dogs or cats", "Exhibit B - Rules", *rules],
        ):  # fmt: skip
            with self.subTest(lines=lines[:3]):
                self.assertRegex("; ".join(splitting.split([*body(range(1, 22)), *lines]).doubts), "clause 22 may go on behind|the text behind .* may be an exhibit")

    def test_an_exhibit_in_front_of_the_signatures_leaves_a_doubt(self) -> None:
        heads = (["EXHIBIT A", "HOUSE RULES"], ["Exhibit A"], ["Exhibit A - House Rules"], ["GUARANTY OF LEASE"], ["Work Letter"], ["EXHIBIT A", "PLAN", "EXHIBIT B", "HOUSE RULES"])
        for lead in (
            "Rules. Tenant shall obey the rules in Exhibit A, which is attached.", "Papers. The attached list is a part of this Lease.",
            "Papers. Tenant shall return all documents within ten days following the end of the Term.",
            "Papers. Tenant has read the documents and knows the rules described below.", "Papers. Tenant has read the exhibits.", f"Hall. {LONG}",
        ):  # fmt: skip
            for head in heads:
                with self.subTest(lead=lead, head=head):
                    got = splitting.split([*body(range(1, 23)), f"23. {lead}", *head, HOUSE, SIGNED])
                    self.assertIn("may be an exhibit and not clause 23", "; ".join(got.doubts))

    def test_an_exhibit_with_its_title_above_its_numbers_raises_no_doubt(self) -> None:
        plain, rules = f"22. Hall. {LONG}", body(range(1, 9), HOUSE)
        for lines in (
            [plain, "Exhibit A", "House Rules", *rules],
            [plain, "Exhibit A - Rules", "HOUSE RULES", *rules],
            [plain, "EXHIBIT A", "FLOOR PLAN", "EXHIBIT B", "HOUSE RULES", *rules],
        ):  # fmt: skip
            with self.subTest(lines=lines[:3]):
                self.assertEqual(splitting.split([*body(range(1, 22)), *lines]).doubts, [])

    def test_last_clauses_without_a_stop_leave_a_doubt(self) -> None:
        for line in (f"21 NOTICES. {LONG}", f"21 - Notices. {LONG}"):
            got = splitting.split([*body(range(1, 21)), line, f"22 LAW. {LONG}", SIGNED])
            self.assertIn("its number cannot be read: 21", "; ".join(got.doubts))
        self.assertEqual(splitting.split([*body(range(1, 21)), "Send it to", "12 Main Street", SIGNED]).doubts, [])


class ShortDemandsAboveParts(unittest.TestCase):
    def kept(self, line: str) -> bool:
        got = splitting.split([*body(range(1, 7)), *line.split("\n"), f"7.1 Food. {LONG}", f"7.2 Care. {LONG}", *body(range(8, 23)), SIGNED])
        self.assertEqual([doubt for doubt in got.doubts if doubt != "the clauses are numbered in two ways"], [])
        self.assertEqual("7" in [c.number for c in got.clauses], line.split("\n")[-1] in "\n".join(c.text for c in got.clauses))
        return "7" in [c.number for c in got.clauses]

    def test_a_demand_or_a_sentence_is_a_clause(self) -> None:
        for words in (
            GOATS, GOATS.rstrip("."), GOATS.upper(), "Landlord may enter at any hour.", "Pets are forbidden", "Rent is due on the first day of each month.",
            "No pets on the roof of the Building.", "Landlord cleans the windows of the Building at night.", "Tenant agrees to feed the cat", "Visitors cannot park in the garage",
            "No smoking.", "Pets prohibited.", "Tenant to sweep the hall", "Landlord not to raise the rent", "Rent due monthly in advance:",
        ):  # fmt: skip
            for shown in (f"7. {words}", f"ARTICLE 7\n{words}", f"Section 7. {words}"):
                self.assertTrue(self.kept(shown), shown)

    def test_the_parts_know_the_short_demand_as_their_title(self) -> None:
        for title in ("Use of the Premises", "Use of the premises by tenant.", "Tenant shall use the Premises with care."):
            got = splitting.split([*body(range(1, 7)), f"7. {title}", f"7.1 Food. {LONG}", f"7.2 Care. {LONG}", *body(range(8, 23)), SIGNED])
            self.assertEqual([c.article for c in got.clauses if c.number.startswith("7.")], [title.rstrip(".")] * 2)

    def test_a_title_is_not(self) -> None:
        for title in (
            "Use", "USE OF THE PREMISES.", "Repairs by Landlord.", "Damage by Fire or Other Casualty.", "Services and Utilities", "Landlord's Covenants",
            "Tenant's Agreements and Permitted Uses", "Assignment and Subletting by Tenant.", "Condition of the Premises; As Is", "NO WAIVER OF RIGHTS",
            "No Partnership between Landlord and Tenant.", "Rules and regulations", "Notice from Tenant to Landlord", "Landlord to Tenant Notices", "Prohibited Uses", "Rent:", "Rent, taxes and other charges",
        ):  # fmt: skip
            self.assertFalse(self.kept(f"7. {title}"), title)
            self.assertFalse(self.kept(f"ARTICLE 7\n{title.rstrip('.')}"), title)


class CrossReferences(unittest.TestCase):
    def test_a_line_that_names_another_clause_opens_nothing(self) -> None:
        for line in (
            f"Section 13 of this Lease applies as well. {LONG}",
            f"Section 13 Rights of Landlord do not end when this Lease ends for any reason. {LONG}",
        ):
            got = split([*body(range(1, 13)), line, *body(range(13, 23))])
            self.assertEqual([c.heading for c in got], [topic(n) for n in range(1, 23)])
        many = [f"Section 4 of this Lease applies to part {part} too. {LONG}" for part in "abcdef"]
        got = split([*body(range(1, 10)), *many, *body(range(10, 23))])
        self.assertEqual([c.heading for c in got], [topic(n) for n in range(1, 23)])

    def test_a_clause_begins_where_its_number_first_stands(self) -> None:
        got = split([*body(range(1, 14)), f"Section 13 Again. {LONG}", *body(range(14, 23))])
        self.assertEqual([c.heading for c in got], [topic(n) for n in range(1, 23)])

    def test_a_sentence_about_an_exhibit_stays_in_the_last_clause(self) -> None:
        line = "Exhibit B, the Work Letter, is part of this Lease."
        self.assertTrue(split([*body(range(1, 23)), line])[-1].text.endswith(line))


class Headings(unittest.TestCase):
    def test_a_long_clause_without_a_stop_stays_above_its_parts(self) -> None:
        lines = ["1. Tenant shall keep the interior in good order and mend whatever it breaks there at its own cost and on time", f"1.1 Use. {LONG}"]
        self.assertEqual([c.number for c in split(lines)], ["1", "1.1"])

    def test_a_list_above_the_first_part_does_not_replace_the_clause(self) -> None:
        got = split([f"1. Use. {LONG}", "1. for work,", "2. for storage,", f"1.1 Part. {LONG}"])
        self.assertEqual([(c.number, c.start) for c in got][0], ("1", 0))
        self.assertEqual(len(got), 2)

    def test_a_short_clause_with_parts_stays(self) -> None:
        lines = [f"1. Use. {LONG}", "2. Term. Five years from the Commencement Date.", f"2.1 Renewal. {LONG}"]
        self.assertEqual([c.number for c in split(lines)], ["1", "2", "2.1"])

    def test_a_title_can_stand_in_the_next_cell(self) -> None:
        lines = [part for n in range(1, 7) for part in (f"{n}.", f"{topic(n)}. {LONG}")]
        self.assertEqual(numbers(lines), [(str(n), topic(n)) for n in range(1, 7)])

    def test_parts_know_the_title_of_their_article(self) -> None:
        got = split(["ARTICLE 1", "PREMISES", f"1.1 Grant. {LONG}", f"1.2 Size. {LONG}", f"2. Term. {LONG}"])
        self.assertEqual([(c.number, c.heading, c.article) for c in got], [("1.1", "Grant", "PREMISES"), ("1.2", "Size", "PREMISES"), ("2", "Term", "")])



def sections(parts: list[tuple[int, int]], words: str = LONG) -> list[str]:
    out = []
    for a, b in parts:
        out += [f"ARTICLE {a}", topic(a).upper()] if b == 1 else []
        out.append(f"{a}.{b} {topic(b)}. {words}")
    return out


class WhatDoesNotAddUp(unittest.TestCase):
    """A split is right, or it says that something does not add up."""

    PARTS = [(a, b) for a in range(1, 9) for b in range(1, 6)]

    def test_ordinary_leases_raise_no_doubt(self) -> None:
        for seed in range(60):
            page, _ = lease(seed, STYLES[seed % 3], dots=seed % 2 == 0)
            self.assertEqual(splitting.split(paragraphs(page)).doubts, [], f"lease {seed}")

    def test_a_short_first_section_under_full_contents(self) -> None:
        for dots in ("", " 3"):
            contents = [line for a, b in self.PARTS for line in ([f"ARTICLE {a} {topic(a).upper()}{dots}"] if b == 1 else []) + [f"{a}.{b} {topic(b)}{dots}"]]
            for short in (1, 2, 3):
                lines = sections(self.PARTS)
                for b in range(1, short + 1):
                    lines[lines.index(f"1.{b} {topic(b)}. {LONG}")] = f"1.{b} {topic(b)}. Suite 200."
                got = splitting.split([*contents, *lines, SIGNED])
                with self.subTest(dots=dots, short=short):
                    self.assertEqual([c.number for c in got.clauses], [f"{a}.{b}" for a, b in self.PARTS])
                    self.assertEqual(got.clauses[0].text, f"1.1 {topic(1)}. Suite 200.")
                    self.assertEqual(got.doubts, [])

    def test_sections_called_sections_under_full_contents(self) -> None:
        contents = [line for a, b in self.PARTS for line in ([f"ARTICLE {a} {topic(a).upper()}"] if b == 1 else []) + [f"Section {a}.{b} {topic(b)}"]]
        for short in (1, 2):
            lines = [f"Section {line}" if line[0].isdigit() else line for line in sections(self.PARTS)]
            for b in range(1, short + 1):
                lines[lines.index(f"Section 1.{b} {topic(b)}. {LONG}")] = f"Section 1.{b} {topic(b)}. Suite 200."
            got = splitting.split([*contents, *lines, SIGNED])
            with self.subTest(short=short):
                self.assertEqual([c.number for c in got.clauses], [f"{a}.{b}" for a, b in self.PARTS])
                self.assertEqual((got.clauses[0].text, got.doubts), (f"Section 1.1 {topic(1)}. Suite 200.", []))

    def test_opening_words_between_the_contents_and_clause_1(self) -> None:
        opening = "THIS LEASE is made as of the first day of May between Example Holdings, as Landlord, and Sample Co., as Tenant, for the space below."
        for dots in ("", " . . . . 3"):
            got = splitting.split([*(f"{n}. {topic(n)}{dots}" for n in range(1, 23)), opening, *body(range(1, 23)), SIGNED])
            self.assertEqual(([c.heading for c in got.clauses], got.doubts), ([topic(n) for n in range(1, 23)], []))
        summary = [f"{n}. Item {topic(n)[-1]}: Suite {n}00 on the floor that the plan shows, with the parking places" for n in range(1, 9)]
        got = splitting.split([*summary, opening, *body(range(1, 23)), SIGNED])
        self.assertTrue([c.heading for c in got.clauses] == [topic(n) for n in range(1, 23)] or got.doubts)

    def test_a_list_further_on_does_not_cut_off_the_start(self) -> None:
        contents = [f"ARTICLE {a} {topic(a).upper()}" for a in range(1, 9)]
        for section in ("1.3", "3.2"):
            lines = sections(self.PARTS)
            lines[lines.index(f"1.1 {topic(1)}. {LONG}")] = f"1.1 {topic(1)}. Suite 200."
            at = next(i for i, line in enumerate(lines) if line.startswith(section)) + 1
            got = splitting.split([*contents, *lines[:at], *(f"{n}. {LONG}" for n in (1, 2, 3)), *lines[at:]])
            with self.subTest(section=section):
                self.assertEqual([c.number for c in got.clauses], [f"{a}.{b}" for a, b in self.PARTS])

    def test_an_exhibit_line_and_a_list_leave_a_doubt(self) -> None:
        for clause in range(1, 8):
            points = [f"{n}. in writing;" for n in range(1, clause + 1)]
            for line in ("Exhibit A - Floor Plan", "Rules and Regulations"):
                got = splitting.split([*body(range(1, clause + 1)), line, *points, *body(range(clause + 1, 21)), SIGNED])
                with self.subTest(clause=clause, line=line):
                    self.assertTrue(got.doubts or len(got.clauses) == 20)

    def test_two_lists_in_one_clause(self) -> None:
        for clause in range(1, 9):
            for first in range(1, 9):
                for second in range(1, 4):
                    points = [f"{n}. item {topic(n).lower()};" for count in (first, second) for n in range(1, count + 1)]
                    got = splitting.split([*body(range(1, clause + 1)), *points, *body(range(clause + 1, 21)), SIGNED])
                    with self.subTest(clause=clause, first=first, second=second):
                        right = [c.heading for c in got.clauses] == [topic(n) for n in range(1, 21)]
                        self.assertTrue(right or got.doubts)

    def test_other_signs_that_something_is_wrong(self) -> None:
        rules = [f"{n}. {topic(n)}. {HOUSE}" for n in range(1, 26)]
        for lines, doubt in (
            ([*body(range(1, 21)), "LANDLORD:", "MOVE-IN SHEET", *rules], "clause 20 holds 20 numbers, perhaps an exhibit"),
            ([*body(range(1, 14)), "14-18. Intentionally omitted.", *body(range(19, 23))], "19 in clause 13 belongs to no list"),
            ([f"1.1 Use. {LONG}", f"1.4 Rent. {LONG}", f"1.9 Term. {LONG}"], "1.9 opens no clause"),
            (["I. Use", LONG, "II. Term", LONG], "no numbers"),
            ([line for n in (*range(1, 14), 17, 18) for line in (f"ARTICLE {n} {topic(n)}", LONG)], "17 in clause 13 belongs to no list"),
            ([f"7. Rent. {LONG}"], "no clause 1"),
            ([*body(range(1, 4)), "Exhibit A", "1. x;", "2. y;", "3. z;", *body(range(4, 21))], "the lease may go on behind clause 3"),
            ([f"1.1 Use. {LONG}", f"1.2 Rent. {LONG}", f"1.2 Rent. {LONG}", f"1.3 Term. {LONG}"], "1.2 stands twice"),
        ):  # fmt: skip
            with self.subTest(doubt=doubt):
                self.assertIn(doubt, splitting.split(lines).doubts)
        summary = [f"{n}. Item. {HOUSE}" for n in range(1, 7)]
        for lines, doubt in (
            ([*(f"{n}. {topic(n)}" for n in range(1, 8)), "1. in writing,", f"2. with a plan. {LONG}", *body(range(1, 22))], "numbered text stands in front of the first clause"),
            ([*(f"{n}. {topic(n)}" for n in range(1, 8)), "1. in writing,", "2.", f"with a plan. {LONG}", *body(range(1, 22))], "numbered text stands in front of the first clause"),
            ([*summary, *body(range(1, 23))], "the numbers in clause 6 start again and go on as the lease does"),
            ([*(line.replace(".", ")", 1) for line in summary), *body(range(7, 23))], "the clauses are numbered in two ways"),
            ([*body(range(1, 4)), *(f"{n}. item;" for n in range(1, 7)), *body(range(8, 23))], "clause 4 may belong to the list in front of it"),
            ([*body(range(1, 4)), "1. x;", "2. y;", "3. z;", f"4. Added. {LONG}", *body(range(4, 23))], "4 stands twice in a row"),
            ([*summary, "MOVE-IN SHEET", *body(range(1, 5)), *body(range(1, 9)), *body(range(7, 23))], "numbered texts, perhaps the lease itself"),
        ):  # fmt: skip
            with self.subTest(doubt=doubt):
                self.assertIn(doubt, "; ".join(splitting.split(lines).doubts))
        untitled = [*body(range(1, 3)), f"3. {LONG.lower()}", *body(range(4, 6)), *(f"{n}. Point. {HOUSE}" for n in (1, 2, 3)), *body(range(6, 23))]
        self.assertIn("another line in clause 5 looks more like the heading of 3", splitting.split(untitled).doubts)
        seven = [*body(range(1, 10)), *(f"{n}. {HOUSE}" for n in range(1, 8)), *body(range(10, 23)), SIGNED]
        self.assertEqual(splitting.split(seven).doubts, [])
        eight = [*body(range(1, 11)), *(f"{n}. {HOUSE}" for n in range(1, 9)), *body(range(11, 23))]
        self.assertIn("clause 10 holds 8 numbered texts, perhaps the lease itself", splitting.split(eight).doubts)
        points = [f"{n}. Point. {LONG}" for n in range(1, 6)]
        for lines in ([*body(range(1, 4)), "1. x;", "2. y;", "3. z;", *body(range(4, 23)), SIGNED], [*body(range(1, 10)), *points, *body(range(10, 23)), SIGNED]):
            self.assertEqual(splitting.split(lines).doubts, [], "an ordinary list is no reason to doubt")
        many = splitting.split([*body(range(1, 6)), *(f"{n % 3 + 1}. x" for n in range(4000))])
        self.assertIn("only the first 3000 numbers were read", many.doubts)
        self.assertEqual(splitting.split([*body(range(1, 4)), f"Section 9 of this Lease applies. {LONG}", *body(range(4, 8)), SIGNED]).doubts, [])


if __name__ == "__main__":
    unittest.main()
