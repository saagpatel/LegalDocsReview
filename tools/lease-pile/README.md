# Lease pile

Collects office leases that companies filed as public exhibits with the SEC, and
splits them into numbered clauses. It runs by hand, outside the app.

```bash
export SEC_CONTACT=...        # an email address; the SEC asks automated visitors for one
uv run python -m lease_pile gather --want 20
```

It sends one request every half second, keeps each page it fetched, and stops at
the first refusal. It gives up after 200 candidates if too few are usable, and
prints why each one was skipped. Everything lands in `data/`, which stays out of
git: single clauses may be quoted with a link to the filing, whole leases are not
republished.

What counts as usable is in `lease_pile/clean.py`. Two leases that share more than
80 percent of their five-word runs count as one.

## Tests

```bash
uv run python -m unittest
```

The tests use made-up leases and no network. The shape of the SEC's search results
is not documented and has not been checked against the live site yet; if it differs,
`gather` stops with an error instead of reporting an empty pile.
