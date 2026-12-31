# Shelf crawler

[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/18794/badge)](https://www.bestpractices.dev/projects/18794)

A polite crawler that collects facts about books, authors and series from public book
sites for the [Shelf](https://shlf.bid) catalogue, and publishes them as static dumps.

## What it does

1. **Catalogue.** Reads the newest release of the
   [Shelf catalogue](https://github.com/shelf-books/catalogue) from the directory
   `CRAWLER_CATALOGUE`, as published: `books.json` and the parts `books.bin.000`,
   `.001`, … The parts are memory-mapped one behind the other and read in place, never
   joined or loaded whole, so seeding the queue stays under 500 MB of memory. A new
   release (its name in `books.json`; the directory may be a symlink that is swapped)
   is picked up within ten minutes.
2. **Schedule.** Every catalogue work and author goes into a queue in SQLite. Order is by
   popularity rank within each language, in steps that double, so the most read books of
   every language come first and a new release changes few priorities. It is written in
   small transactions, so crawling goes on meanwhile. A target is crawled again after 90
   days, or at once when a new catalogue changes it (title, author, language or links).
   The whole catalogue is queued, so the queue does not run dry.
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
| Goodreads series | series pages | title, number of works, parts with position and Goodreads id, authors |
| Goodreads editions | work editions pages (`/work/editions/<work>?per_page=100`, allowed by robots.txt), from the `goodreads-work` id of Wikidata or of a Goodreads book page | up to 100 editions per work: ISBN, language, date, publisher, format, pages, title; the first edition's book page follows |
| ISFDB series | series pages | title, parent series, tags, parts with id, position and year |
| SFADB | author pages | every award win and nomination with work and year |
| SFE | author entries | name, tags, birth and death years, nationality, birthplace |
| Award lists | SFADB all-nominee lists (Hugo, Nebula, Locus, World Fantasy, Clarke, Stoker, Philip K. Dick, BSFA, Mythopoeic, Shirley Jackson, Sturgeon, Prometheus, Sidewise, British Fantasy, Ditmar, Aurealis), National Book Award, NBCC, Carnegie, CWA Daggers, Deutscher Buchpreis, Nobel Prize in Literature, BBC Big Read | award, result, year and category of the target book (or Nobel laureate) |
| BookBrainz | work, author and series API | titles, sort names, languages, work type; gender, birth, death, places |
| Internet Archive | metadata API of `texts` items | title, creator, date, publisher, language, ISBNs, subjects |
| Project Runeberg | Nordic author pages | name, birth and death years, occupations, country |
| Babelio | book and author pages (JSON-LD) | French titles, authors, date, pages, genres, rating; birth, death, places |
| SensCritique | book and person pages (JSON-LD) | French titles, rating and votes; names, birth, death |
| NooSFere | book, author and series pages | French and original titles, year, series, authors, tags; birth, death, places, country |
| StoryGraph | book pages | title, authors, series and position, pages, first year, editions count, ISBN, format, language, publisher, genres, moods |
| LiveLib | author pages | Russian name, birth, death, places, genres, languages, country |
| Databáze knih | work and author pages | Czech title, authors, ISBN, rating and votes, series and number, genres, tags; birth, death, places |
| literatura.lv | person pages | Latvian name, birth, death, places, roles |
| Douban | works pages | Chinese title, number of editions, edition titles, translators, publishers |
| Bédéthèque (BD Gest') | author and series pages | name, legal name, birth, death, country, roles, website, photo, series; French series title, genre, tags, first year, volumes, origin, writers, artists, albums |
| Moly.hu | book and author pages | Hungarian title, series and number, rating and votes, genres, tags, original title, first year, editions count, ISBNs, publishers, translators, authors; name, nationality, birth, death, places, full name, gender, website, books count, series |
| Fancyclopedia 3 | wiki pages | name or title, birth and death of people, image, categories |
| Hardcover | book and author pages (the page state embedded in the HTML) | title, first date, pages, rating, ratings, reviews and editions counts, cover, ISBN, authors, translators, illustrators, series and position, genres and tags with counts; name, full name, birth and death years, image, books count, Wikipedia titles, website, genres |
| Lubimyczytać | book and author pages | Polish title, authors, cover, rating and votes, publisher, category, format, date, pages, language, ISBN, original title, translator; name, occupation, birth, death, photo |

Site ids come from Wikidata: its page of a work or author adds links such as
`babelio-book:<id>` for the external ids above, `wikidata-author:<item>`,
`wikidata-series:<item>` and `wikidata-edition:<item>` (at most ten) for the authors, series
and editions of a work (the role decides the kind of an item whose class does not, such as a
trilogy or a pseudonym; an edition item gives only `edition`, ISBN and link facts), and `award:<label>` or
`nomination:<label>` for awards. Award lists are fetched only for works (or, for the
Nobel Prize, authors) whose Wikidata item names that award, plus the BBC Big Read for
English works with a Wikidata item. The list page is cached once; the target's title and
author ride along in the URL fragment so that only its own entry is kept.

### Shops

Prices and buy links come from the shops in `facts/src/shops.rs` (`facts::shops`), which the
site shares. For every shop the crate builds a link from an ISBN (`facts::shops::links`), so
a buy link never needs a fetch. Each shop is also a site here (`shop-thalia`, …): for a book
target in one of the shop's languages it asks for the shop's page of the target's first ISBN,
if robots.txt allows that page at the time of the request. A page counts only when it names
the ISBN; it gives `price` (amount with two decimals, detail the ISO currency), `availability`
(schema.org name, such as `InStock`) and `buy` (the page, detail the shop's name), read from
schema.org offers in JSON-LD, `itemprop` microdata or `product:price` meta tags. Shops whose
robots.txt blocks the page (AbeBooks `/servlet/`, Litres `/search/`) are never fetched; only
the link is offered.

| Language | Shops |
| --- | --- |
| en | Amazon US, Barnes & Noble, Bookshop.org, Amazon UK, Waterstones, Bookshop.org UK |
| de | Thalia, Hugendubel, Amazon DE |
| fr | Fnac, Decitre, Amazon FR |
| es, ca | Casa del Libro, Amazon ES |
| it | IBS, Amazon IT |
| nl | bol.com, Amazon NL |
| sv | Adlibris, Bokus, Amazon SE |
| pl | Empik, Amazon PL |
| ja | Amazon JP |
| ru | Litres |
| all | AbeBooks |

Amazon links need an ISBN-10 (`/dp/<isbn10>`), so there are none for 979 ISBNs.

Not crawled:

| Site | Reason |
| --- | --- |
| Open Library, Wikipedia, Inventaire, national libraries, VIAF, ISNI, Gutenberg, Google Books, Amazon | the catalogue imports their dumps |
| Aladin | robots.txt disallows everything for other crawlers |
| Fantastic Fiction | answers with an AWS WAF CAPTCHA |
| Babelio | answers with its own CAPTCHA; its parser stays for when pages can be fetched |
| LibraryThing | the Cloudflare firewall blocks every page (403), and robots.txt only allows `/work/N/t/Slug` |
| Reactor (Tor.com) | the Cloudflare firewall blocks every page ("you have been blocked") |
| Bokus, Adlibris | every page answers with the Vercel security checkpoint |
| Booker Prizes | pages do not load, and there are no Wikidata ids for works |
| Kitapyurdu, Bookmeter | pages load, but there are no Wikidata ids and search needs JavaScript |
| Wikisource | holds texts, not facts; its Wikidata links already reach the crawler as Wikidata |

Book targets carry up to three ISBNs of their catalogue edition as `isbn:<13 digits>`. A book
target without a Wikidata or Goodreads id is looked up at `goodreads.com/book/isbn/<isbn>`.

Every book page of Goodreads, ISFDB (publications), FantLab (editions) and Wikidata (edition
items) also gives `edition` facts, one per edition (see [docs/format.md](docs/format.md)),
which feed the ISBN index of the dump.

StoryGraph author pages answer with 403 even to the browser; book pages work. Hardcover has no
Wikidata ids: the URL is guessed from the title (English works) or the author's name, as on
the site (`the-left-hand-of-darkness`), with title and author in the URL fragment, and a page
is kept only when its title and author match the target. Authors found on its book pages are
followed by their slug.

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
| `edition` | ISBN-13, or the site's edition id | `language\|published\|publisher\|format\|pages\|title` |

Other fields (`publisher`, `format`, `form`, `subject`, `follows`, `followed_by`,
`based_on`, `work`, `country`, `nationality`, `birthplace`, `deathplace`, `occupation`,
`notable_work`, `part`, `legal_name`) hold plain text. Wikidata values that are items
carry the English label as value and the item id (`Q…`) as detail.

Links found on a page are followed in the next round: Wikidata gives `goodreads-book`,
`goodreads-author`, `isfdb-title`, `isfdb-author`, `fantlab-work`, `fantlab-author` and
the items of authors and series (`wikidata:Q…`); book pages of Goodreads, ISFDB and
FantLab give their authors. Ids of sites that are not crawled are kept as `link` facts:
`openlibrary`, `viaf`, `isni`, `loc`, `gnd`, `bnf`, `librarything-work`,
`librarything-author`, `oclc-work`, `oclc`, `idref`, `selibr`, `bne`, `nta`, `bibsys`, `sbn`,
`nla`, `ndl`, `nkc`, `nlp`, `ptbnp`, `nlg`, `j9u`, `worldcat-entity`, `lccn`,
`google-books`, `asin`, `gutenberg-author`, `gutenberg-ebook`, `britannica`, `freebase`,
`google-kg`, as well as `goodreads-series` and `isfdb-series`.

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
- robots.txt is read per origin and read again after a day, so changes are obeyed at run
  time; its `Allow` and `Disallow` rules for `*` and `shelf-crawler` are obeyed, and so is
  `Crawl-delay` (capped at 30 s). As in RFC 9309, a robots.txt that answers 4xx allows
  everything, while 429 or 5xx closes the origin for an hour and no answer for a minute.
- One request at a time per host and at least 1 s between them. Each host has its own
  queue served in turn, so a slow host never holds up the others. Up to
  `CRAWLER_PARALLEL` targets are crawled at once, so many hosts are kept busy.
- 429 and 503 are retried (twice) after `Retry-After` or a growing pause; every failure
  doubles the host's delay (up to 10 minutes) and every success halves it back. A
  host that keeps failing is left alone for an hour.
- HTTP/2, gzip, brotli and deflate; pages are cached for 7 days, then removed a few at
  a time as new ones are stored.
- At most 4 MiB per page; only http(s) on default ports and host names that resolve to
  public addresses, redirects included.
- Goodreads books are read from the JSON that its own pages load
  (`/_next/data/<build>/book/show/<id>.json`, a few KB instead of 150 KB or more). The build
  number comes from the last whole page; without it, or when the JSON is refused, the page
  itself is fetched.
- A headless Chromium is started only for pages that a plain request cannot get (403 or
  almost empty answers, as with pages that need JavaScript). It uses the same
  User-Agent, loads no images, fonts or media, opens at most two tabs and is closed after
  five idle minutes.
- Hosts that answer with a Cloudflare challenge or a Cloudflare 403 are remembered and
  read through [cloudflare-skip](https://crates.io/crates/cloudflare-skip): Chromium
  solves the challenge once, the clearance is kept per host in SQLite until it expires,
  and requests send its cookies with the browser's exact User-Agent, at least 3 s apart.
  Other challenge pages (AWS WAF, CAPTCHAs) count as blocked and are never cached.

## Resources

The service is made for a small shared box: two runtime threads at a lower CPU
priority, at most 32 pages held in memory at once, pages cached gzip-compressed in SQLite
(WAL, prepared statements, claims in batches). Every minute it logs the pages per
minute of each host:

```
metrics: pages www.wikidata.org 58/min, www.goodreads.com 31/min
```

The plain client is reqwest with rustls. Clients that copy a browser's TLS fingerprint
need BoringSSL, a C build, and are not used.

## Settings

| Variable | Default | Meaning |
| --- | --- | --- |
| `CRAWLER_DB` | `crawler.db` | SQLite database (queue, page cache, records) |
| `CRAWLER_OUTPUT` | `dumps` | directory for the dumps |
| `CRAWLER_PARALLEL` | `128` | targets crawled at once |
| `CRAWLER_BROWSER` | `chromium` | Chromium binary for pages that need it; empty turns it off |
| `CRAWLER_RESOLVERS` | | text file with IP addresses of public recursive DNS resolvers, one per line (`#` comments and blank lines ignored); a few of them are asked in turn over UDP with TCP fallback, with a positive and negative cache. Empty uses the system resolver |
| `CRAWLER_DUMP_HOURS` | `24` | hours between dumps |
| `CRAWLER_CATALOGUE` | `/srv/shelf/catalogue` | directory of the newest catalogue release (`books.json`, `books.bin.*`) |

## Output

```
$CRAWLER_OUTPUT/
  current -> .dump-<time>/  the one dump to read; every reader uses this path
    manifest.json         release, counts, every file with size and sha256
    facts.bin.000         indexed binary database in 256 MiB parts
```

Before each dump the stored records are matched again against their current targets:
records of another person or book, and those of targets the catalogue no longer has, move to
the `history` table.

There is only one dump: each new one is written to a hidden directory, `current` is switched
to it atomically, and older dumps are deleted (the one before stays until the next dump, so
downloads in progress finish). Every fact
keeps its provenance (site, the site's id, URL, fetch time) and `sites`, the number of
independent sites that agree on it for the same real entity; disagreements are flagged as
`conflict` facts, never resolved silently. Facts that changed are kept in the `history`
table of the database (the removed facts and when they were replaced). `facts.bin` is sorted by catalogue target and indexed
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
./target/release/crawler seed    # fill the queue if the catalogue release changed
./target/release/crawler run     # crawl the queue
./target/release/crawler dump    # write a dump now
./target/release/crawler lookup book:123   # read the newest dump
./target/release/crawler page goodreads-series https://www.goodreads.com/series/45175
                                 # fetch one page and print what a site reads from it
```

After a change to a parser or to the matching, queue the affected targets again while the
service is stopped. Pages fetched in the last 7 days are parsed from the cache, except
those with misread characters, which are fetched again:

```sh
sqlite3 "$CRAWLER_DB" "UPDATE queue SET done = NULL WHERE (kind, id) IN (
  SELECT substr(target, 1, instr(target, ':') - 1),
    CAST(substr(target, instr(target, ':') + 1) AS INTEGER)
  FROM records WHERE site = 'isfdb-series' OR instr(facts, char(65533)));"
```

Releases attach a static `x86_64-unknown-linux-musl` binary that runs on Alpine Linux.
Install `chromium` there for the browser fallback.

Tests need no network: `cargo test`.

## Contributing

[Issues](https://github.com/shelf-books/crawler/issues) and pull requests are welcome: see
[CONTRIBUTING.md](.github/CONTRIBUTING.md). Report security problems
[privately](.github/SECURITY.md). What changed is in the [changelog](.github/CHANGELOG.md).

The code is mirrored daily on [Codeberg](https://codeberg.org/shelf-books/crawler).

## License

[MIT](LICENSE)
