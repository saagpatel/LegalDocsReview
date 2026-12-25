import unittest
from collections import Counter

from tests import odd, odd_styles


class Odd(unittest.TestCase):
    """A small part of the long counts, which run by hand."""

    def test_hardly_a_wrong_split_goes_without_a_doubt(self) -> None:
        marks = Counter(odd.mark(odd.lease(seed)) for seed in range(400))
        self.assertEqual(marks["wrong without a doubt"], 0)
        self.assertGreater(marks["right without a doubt"], 130, "and not by doubting everything")

    def test_no_amount_is_torn_or_glued(self) -> None:
        self.assertEqual(odd_styles.count(9, 300)[1].total(), 0)


if __name__ == "__main__":
    unittest.main()
