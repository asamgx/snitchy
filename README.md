# snitchy

> Your apps talk. Snitchy tells.

A read-only macOS command-line tool and TUI that answers one question:
**what is using my network, and why?**

**Status:** planning. Nothing is implemented yet.

## Why

Network monitors can tell you that `nsurlsessiond` is downloading at 1.5 MB/s.
That is true, but not useful: it is macOS's shared background downloader, working
on behalf of something else.

Snitchy aims for the useful answer:

> `nsurlsessiond` is downloading a 5.7 GB Apple Intelligence model for
> `mobileassetd`. 65% done.

## Goals

- Show live download and upload rates per app and process.
- Show the servers each one talks to, who owns them, and roughly where they are.
- Explain the real cause behind shared system processes, with the evidence.
- Say "unknown" instead of guessing.
- Keep history locally, with no account or subscription.
- Offer plain text and JSON output as well as the TUI.

## Non-goals

- Blocking traffic or acting as a firewall.
- Inspecting packet contents or decrypting traffic.
- Showing which browser tab is using the network.
- Supporting Linux or Windows, at least for now.

## Privacy

Everything stays on your Mac. IP owner and location lookups use an offline
database, so your connections are never sent to a lookup service.

## Tech stack

| Purpose | Choice |
|---|---|
| Language | Rust |
| TUI | `ratatui` with `crossterm` |
| CLI arguments | `clap` |
| JSON output | `serde`, `serde_json` |
| Errors | `anyhow` |
| Concurrency | Standard threads and channels, no async runtime |
| History (later) | SQLite through `rusqlite` |
| IP owner and location (later) | Offline database |
| Traffic data | macOS `nettop` |
| Cause detection | macOS unified log and files being written |

## Roadmap

See [ROADMAP.md](ROADMAP.md).

## License

[MIT](LICENSE)
