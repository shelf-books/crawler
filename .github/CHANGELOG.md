# Changelog

What changed for people who run the crawler or read its dumps.

## Unreleased

The first release, 0.1.0, will contain:

- A crawler for facts about books, authors and series from 26 sources and prices from
  bookstores in 11 languages. It obeys robots.txt and asks each host one thing at a time.
- One dump, `facts.bin`, with the source of every fact, how many sites agree on it and
  where they contradict each other. It is indexed by catalogue id, site id and ISBN.
- `suspects.jsonl`, with entries that look wrong.
- Records are kept only if name, author, year of birth and kind fit the book or author,
  and links removed on [shlf.bid](https://shlf.bid/edit) stay removed.
- A new catalogue is picked up while the crawler runs, with half the memory of before.
- Security: the parsers of all sites are fuzzed, CodeQL and Semgrep check every change,
  releases carry a signed proof of their origin, and there is a [security
  policy](SECURITY.md).
