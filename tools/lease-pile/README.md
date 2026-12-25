# Lease pile

Tools, outside the app, for turning office leases that were saved as web pages into text
the app's checks can be measured with. They run by hand and use nothing but Python.

`lease_pile/clean.py` turns such a page into paragraphs: without markup, and as far as it
can tell without page numbers and running headers and footers. It would rather leave one of
those in than lose an amount, but it has limits:

- A short line that is repeated at many page breaks stays only once, even if it is part of
  the contract. A small number alone right beside a page break is taken for a page number,
  also one like "iv" or "B-1".
- An empty table cell leaves no trace, so a row can look as if it had one column less.
- Text that a style hides or strikes out is kept like any other. List numbers that a style
  sheet changes are not seen.
- An amount typed in two pieces is read as one when both look the same on paper, whatever units
  their styles use. A size or height that only a style sheet sets is not seen.
- Files that are neither UTF-8 nor Windows-1252 come out garbled.

`lease_pile/split.py` cuts the paragraphs of a lease at its own clause numbers, with plain
code and no model. It tries to leave out the table of contents, a numbered summary in front,
and what stands behind the signatures. Leases are numbered in many ways, and some come out
wrong: numbers without a stop ("1 PREMISES"), "I. Title", "(1) Title", articles whose
sections each start at 1 again, a jump of more than three numbers, a numbered summary in front
with long items, and anything behind a closing that it does not know, such as a guaranty.

So it checks its result against the numbers that it did not use. `Split.doubts` names what
does not add up. Leave a lease with doubts out, or look at it. No doubts do not prove that
the clauses are right. One known case: a signed, numbered amendment in front of the lease in the
same file is taken for the lease. A line that begins with "3D" or "100A Main Street" raises a
doubt without need. Say how many leases were left out: those without doubts lean towards simple
layouts.

## Tests

```bash
uv run python -m unittest
```

They use made-up leases. Real leases are messier; how well these rules do there has not
been measured.

Two longer counts run by hand. They make odd but plausible leases and amounts, know the truth
about each, and print how many came out wrong. For leases, the number that matters is "wrong
without a doubt".

```bash
uv run python -m tests.odd --count 2000 --seed 1
uv run python -m tests.odd_styles --count 2000 --seed 1
```
