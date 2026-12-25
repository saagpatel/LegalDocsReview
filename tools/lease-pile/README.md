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
- After a 403, a 429 or one of the two block notices it knows ("Undeclared Automated Tool"
  and "Request Rate Threshold Exceeded"), the run sends nothing more.

## Tests

```bash
uv run python -m unittest
```

They use a stand-in site on this computer. Nothing goes to the SEC.
