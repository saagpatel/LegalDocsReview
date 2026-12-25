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

The last clause ends at the signatures or at the heading of an exhibit. When it plainly lists its
exhibits itself ("These papers are attached:", then "Exhibit A - Floor Plan") and the signatures
follow, the list and the text behind it stay in the clause. A line leads in such a list when it ends
with a colon, or speaks of exhibits, schedules and the like with "the following", "named here" or
"listed below". That goes by words, not meaning: if the text is really the exhibit, it is in the
wrong clause without a doubt.

A short line right above numbered parts ("23. Goats" above 23.1) is their title and no clause. It is
both when it holds a word of duty ("shall", "may") or reads like a sentence. That goes by single words
and small letters: "What Is Included" and "Damage by fire and other causes." become short clauses too.
A demand in few words that shows no such sign, such as "NO PETS ON THE ROOF", "Quiet after ten" or
"Rent due monthly", is taken for a title only and left out without a doubt.

So it checks its result against the numbers that it did not use. `Split.doubts` names what
does not add up. Leave a lease with doubts out, or look at it. No doubts do not prove that
the clauses are right. These doubts are about the end of the lease:

- Neither signatures nor an exhibit follow the last clause. The file may be cut off. A whole lease
  that ends without either gets this doubt too.
- The contents go on to a higher number than the last clause.
- Text stands behind the name of an exhibit, and it is not plain whether it is the exhibit or still
  the last clause. With signatures behind it, the text is then in the clause. Or nothing numbered and no signatures follow that name. A lease without signatures
  in front of an exhibit in plain sentences gets this doubt too.
- A line such as "23 NOTICES", with the next number but no stop behind it, stands in the last clause.

These raise no doubt, although something is wrong:

- Numbered lines and then more text behind the name of an exhibit, in front of the signatures: that
  text is lost when the line above the name neither ends with a colon nor speaks of an exhibit.
- "ADDENDUM", "ADDENDUM A - RULES", "HOUSE RULES" and "EXHIBIT A." with a full stop are not seen as
  the heading of an exhibit, so what stands below them stays in the last clause.
- When a clause has a title and text of its own above its parts ("2. Use. Tenant shall use the space
  as follows:" above 2.1), the judge does not know that the parts are about the use. A warehouse named
  only there goes unseen.

One more known case that raises none: a signed, numbered amendment in front of the lease in the
same file is taken for the lease. A line that begins with "3D" or "100A Main Street" raises a
doubt without need. Say how many leases were left out: those without doubts lean towards simple
layouts.

## Collecting a pile

```bash
uv run python -m lease_pile store data
```

`data/` holds the saved pages and `links.tsv`, with one line for each page: its file name, a tab,
and the link of the filing. Nothing is fetched: the pages have to be there already. Everything in
`data/` stays out of git. The result is one file, `data/pile.sqlite`, with the text, the clauses,
the doubts and the link of each candidate. A candidate ends up in one of three groups:

- **kept**: an office lease whose clauses add up. Only these are counted.
- **doubtful**: an office lease with a doubt. The splitter has one, or the title, the premises or
  the use also name a warehouse, a shop, land, equipment and the like, or an office is only
  mentioned in passing. It is stored with its doubts and set apart, and the command says how many
  there are.
- **refused**: with the reason. An amendment, a sublease, a guaranty, a summary, a set of building
  rules, the lease of something else than an office, a title that is not known, or a copy.

`lease_pile/judge.py` goes by the title, the opening, and the clauses on premises and use. It
refuses titles it does not know, so a good lease under a strange title is lost. It knows only the
words on its lists: a lease of another kind of space that also says "general office use" is kept.

A paper is a copy when more than 80 percent of the five-word runs of the shorter one are in the
other. With one word in twenty changed at random, about three copies in four are still seen. With
one in fourteen hardly any is, and the lease counts twice. Two different leases that share four fifths of
their clauses word for word count as one.

A person has the last word. `data/decisions.tsv` holds one line for each decision: `keep` or
`drop`, a tab, and the link. `keep` lets a lease count that was set apart; `drop` takes one out
that was kept by mistake. Both commands and `data/rarity.json` say how many leases were kept and
dropped by hand. Changing a line changes the decision, but taking it out does not. A refused paper
cannot be kept this way. When a lease is dropped, a later copy of it is refused too, even one that
would add up. Read the premises and the use of every kept lease before you count anything: the
judge knows words, not meaning.

A link has to lead into the SEC's archive. Made-up leases use a name that ends in `.test`, which
can never be a real site, and never go into one pile with real ones.

The command ends with 0 when there are 20 clean leases, with 1 when more candidates are needed,
and with 3 when the first 200 candidates gave fewer than 20. Then stop: this way of finding leases
does not work. Good leases added afterwards do not change that.

## Counting demands

```bash
uv run python -m lease_pile count data
```

It reads `data/labels.jsonl`, which a person or a model writes. Nothing here calls a model. Each
line is one label in a fixed form:

```text
{"lease": "https://...", "clause": "7.1", "quote": "Tenant shall ...", "who": "tenant", "duty": "must not", "what": "keep animals in the premises", "limit": "", "trigger": "", "odd": 2}
```

- `who` is tenant, landlord, both or nobody. `duty` is must, must not, may or states.
- `what` says it in 2 to 14 plain words without names, amounts or dates, so that the same demand in
  another lease gets the same phrase.
- `limit` and `trigger` are copied from the quote, or empty.
- `odd`, from 0 to 10, says how surprising the demand is. It can be left out.
- A sentence that only defines or repeats something gets the words "no demand" as its `what`.

A label is refused when its quote is not word for word in that clause, runs over more than one
sentence, or stands in two different ones, when its limit or trigger is not in the quote, or when it has another form. The command
names each refused line.

Every demand gets a mark: **common** (20 percent of the leases or more), **rare** (two leases up to
that) or **single** (no twin found among its five nearest neighbors). With ten leases or fewer
nothing can be rare. A copy of a lease that was reworded a little more than the 80 percent above
allows counts as a second lease, and makes a rare demand out of a single one. The result is
`data/rarity.json`. Three more files say what is open:

- `to-label.jsonl`: clauses with words that no label quotes. Rests of up to three words are left out.
- `to-compare.jsonl`: a demand and one of its five nearest neighbors by shared words. The same
  demand under two labels would count as two. So each pair needs a line in `labels.jsonl`,
  `{"same": ["tenant must: ...", "tenant must: ..."]}` or the same with `different`.
- `to-check.jsonl`: sentences with more words of duty ("shall", "may") than labels of a demand.
  This is only a hint: perhaps a demand in them was not named.

The command ends with 0 when the first two are empty, no line is refused and no decision was
skipped, else with 1. What
nobody is asked about, even then:

- one demand in two labels and quite different words. It counts as two. When this was tried on
  purpose, most counts were wrong;
- two different demands under one label. They are counted as one;
- a label that describes its quote badly;
- a demand behind another one under a single "shall" ("pay rent, sweep the hall and feed the
  goldfish"), an odd rest of three words, and a short clause without a title that more text
  follows ("3. No pets. Tenant shall ..."), because "No pets" is taken for the title;
- two sentences that look like one, because the space after the full stop is missing, the next one
  begins with a small letter or a bullet, or the first one ends with "St." or "No.".

## The booklet

```bash
uv run python -m lease_pile booklet data
```

It counts once more and writes `data/booklet.html`: the twelve single demands with the highest
`odd`, word for word, each with the link of its filing. There is no page while there are open
questions.

"Single" only means that no twin was found nearby. So before anything is printed, somebody has to
look for a twin of each of the twelve in the whole list of demands. The command writes both into
`data/to-search.json`. For a clause without a twin, add its line to `labels.jsonl`, such as
`{"alone": "tenant must: ...", "list": "..."}` as it stands there; for one with a twin, add a `same`
line. `list` is the fingerprint of the list that was read. When a demand or a quote in it changes,
the search has to be done again.

The words of the lease come first and largest. The label stands below them, small, and the page says
that it can be wrong. Under it is the whole clause, closed until one opens it, with the quote marked
and with every clause above it (2 above 2.2). The quote itself runs to the full stop, takes the words
that lead into a list with it, and a next sentence that begins like "However". Above it stand the
title of its clause and what the clauses above it say. Such rules miss cases. That is why the whole
clause is there. On paper only the quotes are shown, and it says at each one where the clause goes on.

A label can also say the opposite of the lease. When it says "must" or "may", and the quote, a
title or a clause above it holds a word such as "not", "never" or "unless", or when it says "must not" and there
is no such word, the command lists it under `look` in `data/to-search.json`. Correct the label, or
add `{"right": "tenant must: ...", "words": "..."}` as it stands there. `words` is the fingerprint of
the label and of what was read. This is a hint from single words: it asks too often, and it misses
opposites that use none of them.

A clause that seems to name a company, anywhere in what is shown, is left out, because companies
appear only through the link. That check knows the parties named at the top of the lease and endings such as "Inc.". It
knows no other names, and it also drops some clauses that name nobody. So read the quotes before
you show the page to anybody. The page loads nothing from outside.

To see it with twelve made-up clauses, marked as made up on the page:

```bash
uv run python -m tests.sample /tmp/lease-sample
```

## With real leases

This has not been done yet. Step by step:

1. Read the SEC's current rules for automated access. It asks visitors to name a contact address.
   Set one for your own shell, `export SEC_CONTACT=...`, and never commit it.
2. Put up to 200 filed leases into `data/` as web pages, and list them in `data/links.tsv`. The
   program that fetches them, and uses the address, is not in this folder yet.
3. `uv run python -m lease_pile store data`. When it ends with 3, **stop**: 200 candidates gave
   fewer than 20 clean leases. That is a result. Note the reasons it prints. When it ends with 1,
   add more candidates. When it ends with 0, go on.
4. Read the premises and the use of every lease that is kept or set apart, and write what the judge
   got wrong into `data/decisions.tsv`. Compare 100 clauses with their filings by eye, and go on
   only if at least 90 begin and end where they should. Note how many leases were left out.
5. `uv run python -m lease_pile count data`. Have a model or a person label what is in
   `data/to-label.jsonl`, compare what is in `data/to-compare.jsonl`, and look at
   `data/to-check.jsonl`. Add the answers to `data/labels.jsonl`. Repeat until the command ends
   with 0.
6. `uv run python -m lease_pile booklet data`, and the search for twins that it asks for. Then open
   every link and compare every quote.

## Tests

```bash
uv run python -m unittest
```

They use made-up leases. Real leases are messier; how well these rules do there has not
been measured.

Five longer counts run by hand. They make odd but plausible leases, amounts, papers, labels and booklets, know the truth
about each, and print how many came out wrong. For leases, the number that matters is "wrong
without a doubt".

```bash
uv run python -m tests.odd --count 2000 --seed 1
uv run python -m tests.odd_styles --count 2000 --seed 1
uv run python -m tests.odd_papers --count 2000 --seed 1
uv run python -m tests.odd_labels --count 2000 --seed 1
uv run python -m tests.test_booklet 2000
```

The planted ten: ten odd clauses are hidden in ten made-up leases, one in each. At least nine
have to come back as single, word for word, with at most five false finds. Some clauses of these
leases have a demand right above numbered parts, and half of the leases list their exhibits in the
last clause and go on behind the list. Every sentence, not only the odd ones, has to be offered for a
label in its own clause, and no sentence of an exhibit in any. An eleventh lease breaks off before its
signatures and has to be set apart.

```bash
uv run python -m tests.planted --count 200 --seed 1
```

The labels for it are written by hand, by whoever wrote the leases. Each odd clause is a sentence of
its own among others on its topic, which is the easy case. So it proves that storing, counting and
finding work. It does not prove that a model labels well, nor that real odd clauses are found.

It also shows what happens when some labels of ordinary clauses use other words than the rest, as
if by a slip: they come back as false finds, unless each pair in `to-compare.jsonl` is really looked
at. The labels of the odd clauses never have such a slip, so nothing is shown about that.
