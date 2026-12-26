# Contributing

Bug reports, new sites, ideas and code are all welcome.

| You want to | Go to |
|---|---|
| Report a bug or share an idea | [Issues](https://github.com/shelf-books/crawler/issues) |
| Report a security problem | [SECURITY.md](SECURITY.md) |
| Correct a book | [shlf.bid/edit](https://shlf.bid/edit), no account needed |
| Suggest a site | [Add a site](#add-a-site) |
| Ask that your site is not crawled | An issue, or `shelf-crawler` in your robots.txt |
| Change the code | [Setup](#setup), then [Workflow](#workflow) |

New here? Suggesting a site needs no code. Or add a field that a parser in `src/sites/`
still misses, or pick an issue marked [good first
issue](https://github.com/shelf-books/crawler/labels/good%20first%20issue).

## Who decides

[tn3w](https://github.com/tn3w) maintains the crawler alone: reviews and merges changes,
makes the releases, runs the service and answers security reports. Decisions are made in
the open, in issues and pull requests, and anyone can argue for a different one there.
Contributors write code and report bugs; that needs no special access. Everyone follows
the [Code of Conduct](CODE_OF_CONDUCT.md).

## Setup

You need Linux, the current stable [Rust](https://rustup.rs) and a C compiler.

```sh
cargo build --locked
```

The tests need no internet. To try a parser on a real page:

```sh
cargo run -- page goodreads-series https://www.goodreads.com/series/45175
```

| Path | Holds |
|---|---|
| `src/main.rs` | Commands, settings and the service |
| `src/schedule.rs` | The queue, and turns, pauses and backoff per host |
| `src/fetch.rs`, `src/browser.rs` | Requests, robots.txt, page cache, Chromium |
| `src/sites/` | One parser per site, field names in `fields.rs` |
| `src/crawl.rs`, `src/identity.rs` | From a target to records, and whether a record fits it |
| `src/verify.rs`, `src/suspects.rs` | Agreement between sites, conflicts and suspicious entries |
| `src/dump.rs`, `src/reader.rs` | Writing and reading the dump |
| `src/catalogue.rs`, `src/edits.rs` | Targets of the catalogue, corrections made on shlf.bid |
| `facts/` | The `facts` crate: format of `facts.bin`, ISBNs and shops, shared with the site |
| `fuzz/` | Fuzzing of the parsers |

## Workflow

1. For a large feature, open an issue first so we can agree on it.
2. Fork and branch off `main`. One topic per pull request.
3. Make the change. Every bug fix and every major new feature needs automated tests.
4. Run the checks. Warnings fail them:

   ```sh
   cargo fmt --all --check
   cargo clippy --locked --workspace --all-targets -- -D warnings
   cargo test --locked --workspace
   ```

   For a single test: `cargo test --locked <part of its name>`

5. Update the README and `docs/` if behaviour changed, and [CHANGELOG.md](CHANGELOG.md) if
   users of the crawler or its dumps notice it.
6. Open the pull request. Say what changed and how you tested it.

If you change a parser, fuzz it too, with
[cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) and nightly Rust:

```sh
mkdir -p fuzz/corpus/page
cargo +nightly fuzz run --dev page fuzz/corpus/page fuzz/seeds/page
```

A seed is the name of a site, the address of a page and its content, each on a line of its
own.

### Review

Pull requests from contributors are read line by line before they are merged. A change is
accepted when:

- it fits the project, covers one topic and is no larger than needed
- it trusts nothing in a page and stays polite: robots.txt, one request at a time per host
- `facts.bin` stays readable for the website, or its version number changes
- new dependencies and workflow changes have a reason
- its tests fail without the change and pass with it
- all checks on GitHub pass

## Add a site

The robots.txt of a site must allow its pages, and the catalogue must not import its data
already. Say in the issue which facts it has, in which language, and how a book or author
leads to its page, such as an id on Wikidata.

In the code a site needs a file in `src/sites/` with a test, a line in `sites::all()`, a
seed in `fuzz/seeds/page` and a row in the [README](../README.md#sources). Test pages are
invented, never copied.

## Releases

Versions follow [Semantic Versioning](https://semver.org). The maintainer raises the
version in `Cargo.toml`, renames the section *Unreleased* of the [changelog](CHANGELOG.md)
to that version and pushes a signed tag such as `v0.1.0`. The release then gets that
section as its notes.

## Style

- `rustfmt` formats the code and Clippy checks it.
- Follow the surrounding code. Less code beats more code.
- Self-documenting names, early returns, shallow nesting, at most 90 characters per line.
- No comments that repeat the code.
- Every source file starts with the copyright and license lines the others have.

## License

The code is under the [MIT license](../LICENSE), and so is what you contribute.
