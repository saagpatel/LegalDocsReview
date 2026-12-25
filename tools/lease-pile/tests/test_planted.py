import contextlib
import io
import tempfile
import unittest
from pathlib import Path

from lease_pile.store import Pile
from tests import planted
from tests.varied import LABELS, ODD, ORDINARY, pile


class Planted(unittest.TestCase):
    def test_ten_odd_clauses_come_back_in_their_exact_words(self) -> None:
        for seed in range(4):
            with tempfile.TemporaryDirectory() as name, contextlib.redirect_stdout(io.StringIO()):
                folder = Path(name)
                truth = planted.prepare(folder, seed)
                result = planted.hunt(folder, truth)
                store = Pile(folder / "pile.sqlite")
                texts = [text for (text,) in store.db.execute("SELECT text FROM leases WHERE status = 'kept'")]
                store.db.close()
            self.assertEqual((len(texts), len(set(result.found)), result.false, result.settled), (10, 10, [], True), seed)
            for quote in result.found:
                self.assertEqual(sum(quote in text for text in texts), 1)
                self.assertIn(quote, {sentence for _, sentence in ODD.values()})

    def test_a_few_labels_in_other_words(self) -> None:
        careful = planted.run(1, slips=0.05)
        self.assertGreaterEqual(len(careful.found), planted.ENOUGH)
        self.assertLessEqual(len(careful.false), planted.MOST_FALSE)
        careless = planted.run(1, slips=0.05, compare=False)
        self.assertGreater(len(careless.false), planted.MOST_FALSE, "the comparing is what keeps false finds out")

    def test_the_made_up_pile_is_what_it_says(self) -> None:
        self.assertEqual(set(LABELS), planted.ORDINARY_KEYS | set(ODD))
        self.assertEqual(len(set(LABELS.values())), len(LABELS), "two demands with one label would be counted as one")
        self.assertTrue(all(2 <= len(what.split()) <= 14 for _, _, what in LABELS.values()))
        self.assertTrue(all(topic in ORDINARY for topic, _ in ODD.values()))
        for lease in pile(10, 3):
            self.assertEqual(sum(key in ODD for key in lease.truth.values()), 1)
            self.assertTrue(all(sentence in lease.page for sentence in lease.truth))


if __name__ == "__main__":
    unittest.main()
