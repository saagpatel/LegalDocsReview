import contextlib
import io
import random
import re
import tempfile
import unittest
from pathlib import Path

from lease_pile.clean import paragraphs
from lease_pile.split import Split, split
from lease_pile.store import Pile
from tests import planted
from tests.varied import LABELS, LEAD_IN, ODD, ORDINARY, MadeUp, cut_off, pile, unclear


def astray(lease: MadeUp, got: Split) -> list[str]:
    return planted.astray(lease, [(one.number, one.text, one.heading) for one in got.clauses])


class Planted(unittest.TestCase):
    def test_ten_odd_clauses_come_back_in_their_exact_words(self) -> None:
        for seed in range(4):
            with tempfile.TemporaryDirectory() as name, contextlib.redirect_stdout(io.StringIO()):
                folder = Path(name)
                truth = planted.prepare(folder, seed)
                result = planted.hunt(folder, truth)
                loss = planted.loss(folder, seed)
                store = Pile(folder / "pile.sqlite")
                texts = [text for (text,) in store.db.execute("SELECT text FROM leases WHERE status = 'kept'")]
                store.db.close()
            self.assertEqual((len(texts), len(result.found), result.false, result.settled), (10, 10, [], True), seed)
            self.assertEqual((loss.sentences, loss.cut_off), ([], "doubtful"), seed)
            for quote in result.found:
                self.assertEqual(sum(quote in text for text in texts), 1)
                self.assertIn(quote, {sentence for _, sentence in ODD.values()})

    def test_every_sentence_of_a_made_up_lease_is_in_its_own_clause(self) -> None:
        for seed in range(12):
            for at, lease in enumerate(pile(10, seed)):
                got = split(paragraphs(lease.page))
                with self.subTest(seed=seed, lease=at):
                    self.assertEqual(astray(lease, got), [])
                    self.assertEqual(got.doubts, [])

    def test_a_lease_that_breaks_off_is_doubted(self) -> None:
        for seed in range(200):
            self.assertTrue(split(paragraphs(cut_off(seed))).doubts, seed)

    def test_an_exhibit_in_front_of_the_signatures_is_no_clause_or_leaves_a_doubt(self) -> None:
        clean = 0
        for seed in range(300):
            lease = unclear(seed)
            got = split(paragraphs(lease.page))
            clean += not got.doubts
            with self.subTest(seed=seed):
                self.assertEqual([] if got.doubts else astray(lease, got), [])
        self.assertGreater(clean, 20, "and not by doubting everything")

    def test_a_lost_sentence_is_noticed(self) -> None:
        lease = pile(1, 5, 0)[0]
        for sentence in random.Random(5).sample(list(lease.truth), 20):
            got = split(paragraphs(lease.page.replace(sentence, "")))
            self.assertIn(sentence, astray(lease, got))

    def test_a_few_labels_in_other_words(self) -> None:
        careful, _ = planted.run(1, slips=0.05)
        self.assertGreaterEqual(len(careful.found), planted.ENOUGH)
        self.assertLessEqual(len(careful.false), planted.MOST_FALSE)
        careless, _ = planted.run(1, slips=0.05, compare=False)
        self.assertGreater(len(careless.false), planted.MOST_FALSE, "the comparing is what keeps false finds out")

    def test_the_made_up_pile_is_what_it_says(self) -> None:
        self.assertEqual(set(LABELS), planted.ORDINARY_KEYS | set(ODD))
        self.assertEqual(len(set(LABELS.values())), len(LABELS), "two demands with one label would be counted as one")
        self.assertTrue(all(2 <= len(what.split()) <= 14 for _, _, what in LABELS.values()))
        self.assertTrue(all(topic in ORDINARY for topic, _ in ODD.values()))
        leases = pile(10, 3)
        self.assertEqual(sum(any(line in lease.truth for line in LEAD_IN) for lease in leases), 5, "half of them list their papers")
        self.assertGreater(sum(len(re.findall(r"<p>\d+\.1 ", lease.page)) for lease in leases), 20, "and many clauses have parts")
        for lease in leases:
            self.assertEqual(sum(key in ODD for key in lease.truth.values()), 1)
            self.assertTrue(all(sentence in lease.page for sentence in lease.truth))


if __name__ == "__main__":
    unittest.main()
