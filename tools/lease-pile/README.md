# Lease pile

Tools for collecting office leases that companies filed as public exhibits with the
SEC. They run by hand, outside the app.

`lease_pile/fetch.py` does the fetching:

- It needs an email address in `SEC_CONTACT`, because the SEC asks automated visitors
  for one. The address goes into the request header and nowhere else.
- It sends at most one request every half second, only to the SEC, and follows no
  redirects.
- It keeps each filing it fetched, once the filing has arrived whole, and does not ask
  for it again. Search results are not kept.
- Only one run at a time can use a cache folder, so two runs on the same folder cannot
  double the pace.
- The run sends nothing more after an answer it can read as a 403 or 429, or after a page
  that says "Undeclared Automated Tool" or "Request Rate Threshold Exceeded" in plain text.

## Tests

```bash
uv run python -m unittest
```

They use a stand-in site on this computer. Nothing goes to the SEC.
