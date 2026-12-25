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
- Files that are neither UTF-8 nor Windows-1252 come out garbled.

`lease_pile/split.py` cuts the paragraphs of a lease at its own clause numbers, with plain
code and no model. It leaves out the table of contents, a numbered summary in front, and
what stands behind the signatures, unless the numbers of the lease carry on there. Two
styles are not understood: numbers without a stop ("1 PREMISES"), and articles whose
sections each start at 1 again.

## Tests

```bash
uv run python -m unittest
```

They use made-up leases. Real leases are messier; how well these rules do there has not
been measured.
