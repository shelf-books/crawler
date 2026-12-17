# Dump format

Format 1. Writer: `src/dump.rs`. Reader: the `facts` crate in `facts/`, which the crawler and
the site share. A reader refuses other formats.

## Files

```
current/
  manifest.json
  facts.bin.000         the indexed database, cut into parts
  facts.bin.001
  facts-000.jsonl.zst   the same data as JSON lines, for anyone
  facts-001.jsonl.zst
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
| `counts` | `targets`, `entities`, `facts` |
| `facts_bin` | `size` and `sha256` of the whole `facts.bin`, `parts` its file names in order |
| `files` | every file with `name`, `size`, `sha256` |

`facts.bin` is cut into parts of exactly 256 MiB (the last one shorter) without regard to
what is in them, so `cat facts.bin.* > facts.bin` gives the whole. Each part is a whole
number of memory pages: a server maps them one behind the other into one reserved range
and reads the file as one slice, as with `books.bin`.

## Data

A *target* is a catalogue work (`book`) or author (`author`) or series (`series`) by its
catalogue number. An *entity* is what one site says about one of its own pages, found while
crawling a target: site, kind, the site's id, URL, when it was fetched and its facts. The
same site entity can belong to several targets (an author page reached from many books).

A *fact* is `field`, `value`, `detail` (the qualifier: a linked site id, a language, a
position, an award result) and `sites`: how many sites state the same field and value
(case and outer spaces ignored) for an entity of the same kind within the target. `sites`
of 1 means only this site says so.

## JSON lines

One entity per line, sorted by target, zstd compressed:

```json
{"site":"isfdb","kind":"book","id":"4242","url":"https://www.isfdb.org/cgi-bin/title.cgi?4242",
 "target":"book:123","fetched":1797437760,
 "facts":[{"field":"series","value":"Orchards","detail":"55","sites":1},
          {"field":"date","value":"1988","sites":2}]}
```

`detail` is left out when empty. `zstd -dc facts-*.jsonl.zst | jq` reads it.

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
| 8 | 4 | u32 section count, 6 |
| 12 | 40 each | per section: 24 byte NUL padded name, u64 offset, u64 length |

Data starts at byte 256. Sections start at multiples of 8; readers find them by name.

### Sections

| Section | Content |
| --- | --- |
| `blocks` | zstd frames, one per block, one after the other |
| `meta` | `key=value` lines: `format`, `release`, `catalogue`, `created` |
| `names` | varint count, then that many texts: site and field names, numbered from 0 |
| `block_starts` | u64 per block: offset of its frame in `blocks`, then one more u64 for the end |
| `targets` | 16 byte rows sorted by key: u64 key, u32 block, u32 offset in the unpacked block |
| `refs` | 12 byte rows sorted by hash: u64 hash, u32 row in `targets` |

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
- **By site id:** hash, binary search `refs`, then for each row the lookup above, keeping
  targets whose record holds that site, kind and id.

Both touch a few pages of the index and one block: about 30 µs. Opening reads the header
and `names` only.

## Building

One pass over the records sorted by target: each target's entities are grouped, their
`sites` counted, appended to the current block and written to the JSON lines. Blocks are
compressed and written as they fill; only the two index arrays stay in memory (16 bytes
per target and per entity) until the end, when the small sections and then the header are
written. Then the file is cut into parts. Each dump is built from scratch.
