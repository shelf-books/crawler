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
| Wikidata | item pages | labels, short descriptions, titles, authors, dates, pages, ISBNs, genres, subjects, series, awards, setting, birth and death, places, pseudonyms, ids of the other sites |
| Goodreads | book and author pages | titles, original titles, dates, publisher, pages, format, ISBNs, language, genres, series and position, awards, places, characters, rating and counts, authors; birth, death, genres, influences, website |
| ISFDB | title and author pages | title, date, type, length, authors, series and number, tags, translations, awards; legal name, birth, death, language, alternate names, web pages |
| FantLab | work and author API | Russian and original titles, year, type, rating and votes, genres, awards, cycles; names, birth, death, country |

Each entity keeps the site's own id and URL. Long texts such as blurbs, reviews and
biographies are never copied: only short facts and the short descriptions of Wikidata.
Sources that the catalogue already imports from dumps (Open Library, Wikipedia, national
libraries) are not crawled.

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
  latest                      name of the newest dump
  crawl-2026-12-16/
    manifest.json
    author-000.jsonl.gz
    book-000.jsonl.gz
    book-001.jsonl.gz
    series-000.jsonl.gz
```

A dump is written to a hidden directory and renamed into place when complete. Files are
at most 256 MiB and split into numbered parts. `manifest.json`:

```json
{
  "format": 1,
  "created": 1797437760,
  "catalogue": "2026-12-13-4",
  "files": [
    {"name": "book-000.jsonl.gz", "kind": "book", "records": 1200, "size": 81234,
     "sha256": "…"}
  ]
}
```

Each line is one entity found on one site for one catalogue target:

```json
{"site": "isfdb", "id": "4242", "url": "https://www.isfdb.org/cgi-bin/title.cgi?4242",
 "target": "book:123", "fetched": 1797437760,
 "facts": [{"field": "series", "value": "Orchards", "detail": "55"},
           {"field": "award", "value": "Lantern Prize", "detail": "won 1988"}]}
```

`target` is the catalogue work (`book:<work>`) or author (`author:<number>`) the page
was reached from. `detail` holds the qualifier of a fact: a site's id for a linked
entity, a language, a position or an award result.

## Run

```sh
cargo build --release
./target/release/crawler serve   # everything: catalogue checks, crawling, dumps
./target/release/crawler seed    # download the catalogue if changed and fill the queue
./target/release/crawler run     # crawl the queue
./target/release/crawler dump    # write a dump now
```

Releases attach a static `x86_64-unknown-linux-musl` binary that runs on Alpine Linux.
Install `chromium` there for the browser fallback.

Tests need no network: `cargo test`.

## License

MIT
