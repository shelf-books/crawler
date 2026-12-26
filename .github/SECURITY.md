# Security Policy

## Supported versions

The latest `main` and the newest release.

## Reporting a vulnerability

Report privately through [GitHub Security
Advisories](https://github.com/shelf-books/crawler/security/advisories/new). Please do not
open a public issue.

Include the commit, steps to reproduce and the impact you see. Expect a first reply within
seven days and a fix or a plan before any public disclosure.

## Scope

Relevant reports: a page that runs code, stops the crawler, makes it reach servers in a
private network or read and write other files than its own, and ways to get around
robots.txt or the pauses between requests.

Wrong book data is not a security problem: [correct it](https://shlf.bid/edit) instead.

## What you can expect

- The crawler only reads public pages and never signs in anywhere.
- It collects facts about published books and their authors, never about readers.
- It obeys robots.txt and names itself, so a site can always refuse it.
- It opens no port. It writes only to its database, its output directory and the profile
  of its browser.

## How the crawler is protected

Everything that comes from outside is untrusted:

| From outside | What could go wrong | Protection |
|---|---|---|
| Pages | Crafted pages stop the crawler or run code | Parsers in Rust without `unsafe` that only read text, at most 4 MiB per page. They are fuzzed on every change |
| Links and redirects | Requests to a private network | Only http and https on their usual ports, public names and public addresses, also after a redirect |
| Pages that need a browser | Scripts of a page | Chromium runs headless with a profile of its own, at most two tabs, and is closed when idle |
| Slow or failing sites | The crawler hangs or floods a site | Time limits, one request at a time per host, growing pauses |
| Corrections from shlf.bid | Replaced lists | HTTPS. They can only remove links, not add any |
| Pull requests | Workflows that leak a token or publish a release | Workflows can only read the repository and have no secrets. Actions are pinned to a commit |

The only `unsafe` code starts Chromium, in [`src/browser.rs`](../src/browser.rs), and
lowers the priority of the process, in [`src/main.rs`](../src/main.rs). CodeQL and Semgrep
check every change, and Dependabot reports vulnerable dependencies.

## Verify a release

Releases are built by GitHub from the tagged commit and carry a signed proof of that. Only
the maintainer can create the tag, and nobody can move or delete it.

```sh
gh attestation verify crawler-x86_64-linux-musl --repo shelf-books/crawler
```

## Known limits

- Chromium looks up names itself, so the check for public addresses does not cover what a
  page loads there. Run the crawler where it cannot reach private services.
- As root, or where the system forbids it, Chromium runs without its sandbox when it
  solves a Cloudflare challenge. Run the crawler as an ordinary user.
- `facts` trusts the contents of a `facts.bin`. Compare files from elsewhere with the
  SHA-256 in `manifest.json` first.
