# Shelf crawler

A polite crawler that collects facts about books, authors and series from public book
sites for the [Shelf](https://shlf.bid) catalogue, and publishes them as static dumps.

## What it does

1. **Catalogue.** Downloads the newest `books.bin` of the
   [Shelf catalogue](https://github.com/shelf-books/catalogue) from
   `CRAWLER_CATALOGUE_URL` when its release changed. The file comes in parts
   (`books.bin.000`, `.001`, …); they are joined and checked against the sha256 sums of
   `books.json` (each part and the whole file). Without `books.json` the parts are taken
   from the directory listing and the release from `manifest.json`.
2. **Schedule.** Every catalogue work and author goes into a queue in SQLite. Order is by
   popularity rank within each language, so the most read books of every language come
   first. A target is crawled again after 90 days, or at once when a new catalogue
   changes it (title, author, language or links). The whole catalogue is queued, so the
   queue does not run dry.
3. **Crawl.** For each target the sites listed below turn the target's links (such as
   its Wikidata item) into page URLs. Pages are fetched, parsed into entities and their
   facts, and new links found on a page (for example the Goodreads id on a Wikidata page)
   lead to more pages, up to three rounds.
4. **Dump.** Every `CRAWLER_DUMP_HOURS` a dump of everything collected is written to
   `CRAWLER_OUTPUT`.

## Sources

| Site | Pages | Facts |
| --- | --- | --- |
| Wikidata | item pages (`/wiki/Q…`; the API and `Special:EntityData` are closed to crawlers by robots.txt) | labels, descriptions and aliases, Wikipedia titles in the catalogue languages, monolingual titles, authors, translators, illustrators, editors, dates, pages, ISBNs, publisher, form, genres, subjects, series with ordinal (P179 + P1545), follows and followed by, awards and nominations with year (P585) and category, characters, settings, period, editions count, cover; birth and death, places, nationality, gender, occupations, pseudonyms, influences, website, image; ids of other sites |
| Goodreads | book and author pages | edition title, language, dates, publisher, pages, format, ISBNs, cover, genres, work id, original title, rating and counts, awards with year and category, places, characters, authors, translators, illustrators, editors, series and position; author name, image, birth, death, birthplace, genres, influences, website, rating and counts, works and followers |
| ISFDB | title and author pages | title, date, type and length, language, authors, editors, series and number, tags with counts, user rating and votes, variant of, translations, awards with year and category, publications (count, ISBNs, publishers, formats), web pages; legal name, birth, death, language, alternate names, tags, web pages |
| FantLab | work and author API | Russian, original and other titles, original language, year, type, rating, votes and reviews, editions count, cover, authors, genres, setting, period, audience and tags with votes, awards with year and category, translations and translators, ISBNs and publishers of editions, cycles; names, birth, death, country, gender, image, pseudonyms, sites, works and editions count |

Each entity keeps the site's own id and URL. Long texts such as blurbs, reviews and
biographies are never copied: only short facts and the short descriptions of Wikidata.
Sources that the catalogue already imports from dumps (Open Library, Wikipedia, national
libraries) are not crawled.

## Fields

All sites use the field names of `src/sites/fields.rs`. A fact is `field`, `value` and an
optional `detail`:

| Field | Value | Detail |
| --- | --- | --- |
| `title`, `alt_title`, `subtitle`, `original_title`, `name`, `alt_name`, `original_name`, `description` | text | language code |
| `translation` | translated title | `<language> <year>` |
| `wikipedia` | article title | language code |
| `author`, `translator`, `illustrator`, `editor`, `pseudonym`, `influence` | name | the person's id on the same site |
| `series` | series name | series id |
| `series_position` | number as given (`1`, `2.5`) | series id |
| `award` | award name | `won\|nominated <year> <category>` |
| `rating` | average | scale (`5` or `10`) |
| `ratings_count`, `reviews_count`, `editions_count`, `works_count`, `followers_count`, `pages` | number | |
| `genre`, `tag`, `setting`, `period`, `audience`, `character` | name | site id or vote count |
| `first_published`, `published`, `born`, `died` | ISO date (`1987`, `1987-03`, `1987-03-03`) | |
| `isbn13`, `isbn10` | digits only | |
| `language`, `original_language` | language code | |
| `gender` | `male`, `female` or the site's label | |
| `cover`, `image`, `website` | URL | |
| `link` | `<site>:<id>` of the same entity elsewhere | |

Other fields (`publisher`, `format`, `form`, `subject`, `follows`, `followed_by`,
`based_on`, `work`, `country`, `nationality`, `birthplace`, `deathplace`, `occupation`,
`notable_work`, `part`, `legal_name`) hold plain text. Wikidata values that are items
carry the English label as value and the item id (`Q…`) as detail.

Links found on a page are followed in the next round: Wikidata gives `goodreads-book`,
`goodreads-author`, `isfdb-title`, `isfdb-author`, `fantlab-work`, `fantlab-author` and
the items of authors and series (`wikidata:Q…`); book pages of Goodreads, ISFDB and
FantLab give their authors. Ids of sites that are not crawled (`openlibrary`, `viaf`,
`isni`, `loc`, `gnd`, `bnf`, `librarything-work`, `librarything-author`, `oclc-work`,
`goodreads-work`, `goodreads-series`, `isfdb-series`) are kept as `link` facts.

Adding a site means one file in `src/sites/` implementing `Site`:

```rust
pub trait Site: Send + Sync {
    fn name(&self) -> &'static str;
    fn urls(&self, target: &Target) -> Vec<String>;
    fn parse(&self, url: &str, body: &str) -> Page;
}
```

and one line in `sites::all()`.

## Politeness

- The User-Agent names the project and this repository:
  `shelf-crawler/<version> (+https://github.com/shelf-books/crawler)`.
- robots.txt is read once per origin; its `Disallow` rules for `*` and `shelf-crawler`
  are obeyed, and so is `Crawl-delay` (capped at 30 s).
- One request at a time per host and at least 1 s between them. Up to `CRAWLER_PARALLEL`
  targets are crawled at once, so many hosts are visited in parallel.
- HTTP/2, gzip, brotli and deflate; pages are cached for 30 days and refreshed with
  `If-None-Match` and `If-Modified-Since`.
- At most 4 MiB per page; only http(s) on default ports and host names that resolve to
  public addresses, redirects included.
- A headless Chromium is started only for pages that a plain request cannot get (blocked
  or almost empty answers, as with pages that need JavaScript). It uses the same
  User-Agent and loads no images, fonts or media.
- ISFDB pages need a browser-solved Cloudflare clearance. Chromium solves the challenge
  once (ticking its checkbox if one is shown) and the clearance cookies are kept per host
  in SQLite until they expire. Requests then send those cookies with the browser's exact
  User-Agent, at least 3 s apart; when they are challenged again, the clearance is
  solved anew, and pages are read through the solving browser tab if that keeps
  happening.

The plain client is reqwest with rustls. Clients that copy a browser's TLS fingerprint
need BoringSSL, a C build, and are not used.

## Settings

| Variable | Default | Meaning |
| --- | --- | --- |
| `CRAWLER_DB` | `crawler.db` | SQLite database (queue, page cache, records); the catalogue is kept in `catalogue/` next to it |
| `CRAWLER_OUTPUT` | `dumps` | directory for the dumps |
| `CRAWLER_PARALLEL` | `32` | targets crawled at once |
| `CRAWLER_BROWSER` | `chromium` | Chromium binary for pages that need it; empty turns it off |
| `CRAWLER_RESOLVERS` | | text file with IP addresses of public recursive DNS resolvers, one per line (`#` comments and blank lines ignored); a few of them are asked in turn over UDP with TCP fallback, with a positive and negative cache. Empty uses the system resolver |
| `CRAWLER_DUMP_HOURS` | `24` | hours between dumps |
| `CRAWLER_CATALOGUE_URL` | `https://dl.shlf.bid/catalogue/` | where `books.bin` is published |

## Output

```
$CRAWLER_OUTPUT/
  latest                  name of the newest dump
  crawl-2026-12-16/
    manifest.json         release, counts, every file with size and sha256
    facts.bin.000         indexed binary database in 256 MiB parts
    facts-000.jsonl.zst   the same as JSON lines, one entity per line
```

A dump is written to a hidden directory and renamed into place when complete. Every fact
keeps its provenance (site, the site's id, URL, fetch time) and `sites`, the number of sites
that agree on it for the same target. `facts.bin` is sorted by catalogue target and indexed
by catalogue id and by site id; a lookup takes about 30 µs on a memory mapped file. The
layout, byte by byte, is in [docs/format.md](docs/format.md). Look up the newest dump with

```sh
crawler lookup book:123          # by catalogue work (author:…, series:…)
crawler lookup isfdb:book:4242   # by site id
```

A JSON line:

```json
{"site": "isfdb", "kind": "book", "id": "4242",
 "url": "https://www.isfdb.org/cgi-bin/title.cgi?4242",
 "target": "book:123", "fetched": 1797437760,
 "facts": [{"field": "series", "value": "Orchards", "detail": "55", "sites": 1},
           {"field": "award", "value": "Lantern Prize", "detail": "won 1988", "sites": 2}]}
```

`target` is the catalogue work (`book:<work>`) or author (`author:<number>`) the page
was reached from. `detail` holds the qualifier of a fact: a site's id for a linked
entity, a language, a position or an award result.

Measured on generated data (1 million targets, 2.5 million entities, 20 million facts;
1.44 GB of plain JSON lines), one core:

| Format | Size | Build | Lookup by id |
| --- | --- | --- | --- |
| `facts.bin` (zstd 9, 64 KiB blocks, indexes) | 112 MB (66 MB data, 46 MB index) | 22 s with the JSON lines | 30 µs |
| JSON lines, zstd 9 | 73 MB | in the above | full scan, 0.7 s |
| JSON lines, gzip 6 | 90 MB | 9 s from plain JSON | full scan |
| Parquet, zstd (pyarrow, 8192 rows per group) | 65 MB | 36 s | 140 ms with a filter |
| SQLite, indexed | 1.12 GB in 5 parts | 48 s | 38 µs, but parts must be joined first |

`facts.bin` gives SQLite's lookup speed at a tenth of its size and needs no library beyond
zstd; the JSON lines are what most open data users want. Run the benchmark with
`cargo test --release benchmark -- --ignored --nocapture`.

## Run

```sh
cargo build --release
./target/release/crawler serve   # everything: catalogue checks, crawling, dumps
./target/release/crawler seed    # download the catalogue if changed and fill the queue
./target/release/crawler run     # crawl the queue
./target/release/crawler dump    # write a dump now
./target/release/crawler lookup book:123   # read the newest dump
```

Releases attach a static `x86_64-unknown-linux-musl` binary that runs on Alpine Linux.
Install `chromium` there for the browser fallback.

Tests need no network: `cargo test`.

## License

MIT
