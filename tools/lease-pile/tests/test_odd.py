import unittest
from collections import Counter

from tests import odd, odd_styles


class Odd(unittest.TestCase):
    """A small part of the long counts, which run by hand."""

    def test_hardly_a_wrong_split_goes_without_a_doubt(self) -> None:
        marks = Counter(odd.mark(odd.lease(seed)) for seed in range(300))
        self.assertEqual(marks["wrong without a doubt"], 0)
        self.assertGreater(marks["right without a doubt"], 120, "and not by doubting everything")

    def test_leases_that_once_went_wrong_in_silence(self) -> None:
        for seed in (
            1000057,
            1000479,
            2000270,
            2000914,
            2001026,
            2001030,
            2001500,
            2001535,
            2001678,
            3000064,
            3000460,
            3001379,
            3001385,
            3001508,
            4000485,
        ):
            self.assertNotEqual(odd.mark(odd.lease(seed)), "wrong without a doubt", seed)

    def test_no_amount_is_torn_or_glued(self) -> None:
        self.assertEqual(odd_styles.count(9, 300)[1].total(), 0)


if __name__ == "__main__":
    unittest.main()
