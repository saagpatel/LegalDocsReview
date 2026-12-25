# Lease pile

Tools, outside the app, for turning office leases that were saved as web pages into text
the app's checks can be measured with. They run by hand and use nothing but Python.

`lease_pile/clean.py` turns such a page into paragraphs: without markup, and as far as it
can tell without page numbers and running headers and footers.

## Tests

```bash
uv run python -m unittest
```

They use made-up leases. Real leases are messier; how well these rules do there has not
been measured.
