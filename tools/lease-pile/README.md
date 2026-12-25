# Lease pile

Tools, outside the app, for turning office leases that were saved as web pages into text
the app's checks can be measured with. They run by hand and use nothing but Python.

`lease_pile/clean.py` turns such a page into paragraphs: without markup, and as far as it
can tell without page numbers and running headers and footers.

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
