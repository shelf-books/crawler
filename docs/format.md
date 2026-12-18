# Dump format

Format 1. Reader and writer: the `facts` crate in `facts/`, which the crawler and the site
share (`facts::Reader`, `facts::Builder`, and `facts::write(&rows)` for test fixtures). The
crawler's dump (`src/dump.rs`) checks the facts of each target (`src/verify.rs`) before it
writes them. A reader refuses other formats.

## Files

```
current/
  manifest.json
  facts.bin.000         the indexed database, cut into parts
  facts.bin.001
  suspects.jsonl        entries that look wrong, for review
```

There is one dump at a time. It is written to a hidden directory `.dump-<time>/`, then the link
`current` is switched to it atomically; the dump before stays until the next one is written.
Every file is at most 256 MiB.

`manifest.json`:

| Field | Value |
| --- | --- |
| `format` | 1 |
| `release` | name of the dump, `crawl-<date>`; `created` tells dumps of one day apart |
| `created` | Unix seconds |
| `catalogue` | release of the catalogue `books.bin` the targets refer to |
| `counts` | `targets`, `entities`, `facts`, `isbns` (indexed ISBNs), `shared_isbns` (ISBNs indexed for more than one target, a hint at duplicate works) |
| `facts_bin` | `size` and `sha256` of the whole `facts.bin`, `parts` its file names in order |
| `files` | every file with `name`, `size`, `sha256` |
| `suspects` | per check the number of lines in `suspects.jsonl` |
| `sites` | per site: `entities`, `facts` (stated facts), `confirmed` (of those, stated by another site too), `conflicts`, `oldest` and `newest` fetch (Unix seconds). `confirmed / facts` and `conflicts / facts` measure how reliable a site is |
| `completeness` | per target kind: `targets`, `complete` (targets with every expected field) and per expected field the percentage of targets that have it |

`facts.bin` is cut into parts of exactly 256 MiB (the last one shorter) without regard to
what is in them, so `cat facts.bin.* > facts.bin` gives the whole. Each part is a whole
number of memory pages: a server maps them one behind the other into one reserved range
and reads the file as one slice, as with `books.bin`.

## suspects.jsonl

UTF-8, one JSON object per line and always the four keys `kind` (`book` or `author`), `id`
(catalogue number), `check` and `detail` (text for people; its form may change). An entry has
at most one line per check, except `shared_record`, which has one per shared record. The
lines of `shared_record` come last; the others are sorted like the targets of `facts.bin`.

```json
{"kind":"author","id":3,"check":"birth_dates","detail":"1951 isfdb:42 | 1932 goodreads:77"}
```

| Check | Two records or facts of the entry's own kind |
| --- | --- |
| `birth_dates`, `death_dates` | two records have no years less than 2 apart |
| `died_before_born` | one record's death year is before its birth year |
| `award_before_publication` | an award 2 or more years before the earliest first publication |
| `original_title_is_series` | a later part of a series has the series name as original title |
| `shared_record` | a site's record belongs to several entries of its kind (5 others at most are named) |
| `broken_text` | a name or title has a replacement character, or an influence is cut off |

## Data

A *target* is a catalogue work (`book`) or author (`author`) or series (`series`) by its
catalogue number. An *entity* is what one site says about one of its own pages, found while
crawling a target: site, kind, the site's id, URL, when it was fetched and its facts. The
same site entity can belong to several targets (an author page reached from many books).

A *fact* is `field`, `value`, `detail` (the qualifier: a linked site id, a language, a
position, an award result) and `sites`: how many independent sites state the same value for
the same real entity within the target. `sites` of 1 means only this site says so.

Entities of one target are matched first. Entities of the target's own kind (the books of a
book target) all describe the target. Other entities (the authors and series of a book) are
matched by ids (an entity's own id, the ids of other sites it links to, ISBNs) and then by
normalized names; two authors of one book never confirm each other. Values are compared
normalized: case, spaces and punctuation are ignored, ISBN-10 counts as its ISBN-13, a
title confirms an alternative or original title, a language name its code, and dates of
different precision agree when one starts with the other (`1987` and `1987-03-03`).

Facts the dump derives have `sites` 0:

| Field | Value | Detail |
| --- | --- | --- |
| `match` | number of the real entity within the target, `0` for the target itself | how it was matched: `id` (shared id or ISBN, high confidence), `name` (same normalized name, medium), `target` (reached from the target's own links only), `single` (matched nothing) |
| `conflict` | a field that holds one value (`born`, `died`, `gender`, `first_published`, `original_language`, `birthplace`, `deathplace`) | the other sites' values that disagree, joined by ` \| `. Nothing is chosen: the reader sees both |
| `changed` | ISO date when the site's facts for this entity last changed | |
| `modified` | ISO date of the page's `Last-Modified` header, where the site sends one | |

An `edition` fact describes one edition of a work: value is its ISBN-13, or the site's own
edition id when it has no ISBN; detail is `language|published|publisher|format|pages|title`
(empty trailing parts are left out, `|` inside a part becomes `/`). `facts::Edition::parse`
reads it.

## Lookup output

`crawler lookup <query>` prints one entity per line as JSON:

```json
{"site":"isfdb","kind":"book","id":"4242","url":"https://www.isfdb.org/cgi-bin/title.cgi?4242",
 "target":"book:123","fetched":1797437760,
 "facts":[{"field":"series","value":"Orchards","detail":"55","sites":1},
          {"field":"date","value":"1988","sites":2}]}
```

`detail` is left out when empty.

## facts.bin layout

Little endian. A *varint* has 7 bits per byte, lowest first, the top bit set on all but the
last. A *text* is a varint byte length and UTF-8.

Kinds are numbered `book` 0, `author` 1, `series` 2. A target's *key* is the u64
`kind << 32 | number`.

### Header

| Offset | Size | Value |
| --- | --- | --- |
| 0 | 4 | `SHCF` |
| 4 | 4 | u32 version, 1 |
| 8 | 4 | u32 section count, 7 |
| 12 | 40 each | per section: 24 byte NUL padded name, u64 offset, u64 length |

Data starts at byte 512 (256 in dumps before the `isbns` section). Sections start at
multiples of 8; readers find them by name and ignore names they do not know, so older
readers read newer dumps.

### Sections

| Section | Content |
| --- | --- |
| `blocks` | zstd frames, one per block, one after the other |
| `meta` | `key=value` lines: `format`, `release`, `catalogue`, `created` |
| `names` | varint count, then that many texts: site and field names, numbered from 0 |
| `block_starts` | u64 per block: offset of its frame in `blocks`, then one more u64 for the end |
| `targets` | 16 byte rows sorted by key: u64 key, u32 block, u32 offset in the unpacked block |
| `refs` | 12 byte rows sorted by hash: u64 hash, u32 row in `targets` |
| `isbns` | 12 byte rows sorted by ISBN: u64 ISBN-13 as a number, u32 row in `targets`. Optional |

A block unpacks to at most about 64 KiB of target records (a single larger record gets a
block of its own). A *target record* is a varint entity count and per entity:

| Value | |
| --- | --- |
| varint | site, number in `names` |
| varint | kind |
| text | the site's id |
| text | URL |
| varint | fetched, Unix seconds |
| varint | fact count, then per fact: varint field (number in `names`), text value, text detail, varint sites |

The `refs` hash is 64-bit FNV-1a (offset basis `0xcbf29ce484222325`, prime
`0x100000001b3`) of `site`, `kind name` and `id` joined by NUL bytes, for example
`isfdb\0book\04242`. Rows of the same hash are adjacent, one per target the entity belongs
to. A reader checks the target record for the entity, so hash collisions only cost time.

### Lookups

- **By catalogue id:** binary search `targets` for the key, unpack the block from
  `block_starts`, read the record at the offset.
- **By ISBN:** `Reader::isbn` normalizes ISBN-10 or ISBN-13, binary searches `isbns` and
  returns every book target with that ISBN. Indexed are the `isbn13`, `isbn10` and
  `edition` facts of the book entities of book targets.
- **By site id:** hash, binary search `refs`, then for each row the lookup above, keeping
  targets whose record holds that site, kind and id.

Both touch a few pages of the index and one block: about 30 µs. Opening reads the header
and `names` only.

## Building

One pass over the records sorted by target: each target's entities are grouped, matched,
their `sites` counted and conflicts flagged, then appended to the current block. Blocks are
compressed and written as they fill; only the index arrays stay in memory (16 bytes
per target, per entity and per indexed ISBN) until the end, when the small sections and then the header are
written. Then the file is cut into parts. Each dump is built from scratch.
