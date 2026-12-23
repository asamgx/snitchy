# snitchy

> Your apps talk. Snitchy tells.

A read-only macOS command-line tool and TUI that answers one question:
**what is using my network, and why?**

**Status:** early development. Snitchy can show which apps are using the network
and where their traffic goes. The rest is on the [roadmap](ROADMAP.md).

## Why

Network monitors can tell you that `nsurlsessiond` is downloading at 1.5 MB/s.
That is true, but not useful: it is macOS's shared background downloader, working
on behalf of something else.

Snitchy aims for the useful answer:

> `nsurlsessiond` is downloading a 5.7 GB Apple Intelligence model for
> `mobileassetd`. 65% done.

## Goals

- Show live download and upload rates for each app, by the name you know it by.
- Show tools running inside another app underneath it.
- Show the IP addresses each app talks to, who owns them and which country they
  are in.
- Explain why the traffic is happening, with the evidence.
- Point out anything worth a closer look, and say why.
- Say "unknown" instead of guessing.
- Keep history locally, with no account or subscription.
- Offer plain text and JSON output as well as the TUI.

## Usage

Build it with a recent version of Rust:

```bash
cargo install --path .
snitchy update-db
snitchy --connections
```

```
App                           Down          Up  Where
Ghostty                   1.2 MB/s    5.4 KB/s  Ireland, United States
  └ git                   1.1 MB/s    5.0 KB/s  Ireland
      203.0.113.5:443     1.1 MB/s    5.0 KB/s  Example Hosting, Ireland
  └ curl                100.0 KB/s     400 B/s  United States
      198.51.100.7:443  100.0 KB/s     400 B/s  Example Cloud, United States
```

`update-db` downloads the country and network data. Run it again every month or so
to stay current. Without it, Snitchy still shows apps and IP addresses.

| Option | What it does |
|---|---|
| `--seconds <N>` | Measure for N seconds instead of 3 |
| `--connections` | List the IP addresses each app talked to |
| `--all` | Include apps and connections that used no data |
| `--json` | Print JSON |

Countries are approximate, and large services often answer from a server near you
rather than from their home country. A VPN hides what its own connections carry.

## Non-goals

- Blocking traffic or acting as a firewall.
- Detecting malware. Snitchy gives you facts to judge for yourself.
- Inspecting packet contents or decrypting traffic.
- Showing which browser tab is using the network.
- Recording in the background while Snitchy is closed.
- Supporting Linux or Windows.

## Privacy

Snitchy is read-only and works without `sudo`. Everything stays on your Mac. IP
owner and country lookups use an offline database, so your connections are never
sent to a lookup service. Only `snitchy update-db` goes online, to download that
database.

## Requirements

macOS 27. Support for other versions is planned.

## Tech stack

| Purpose | Choice |
|---|---|
| Language | Rust |
| TUI | `ratatui` with `crossterm` |
| CLI arguments | `clap` |
| JSON output | `serde`, `serde_json` |
| Errors | `anyhow` |
| Concurrency | Standard threads and channels, no async runtime |
| History | SQLite through `rusqlite` |
| IP owner and country | DB-IP Lite, read offline with `maxminddb` |
| macOS system calls | `libc` |
| Traffic data | macOS `nettop` |
| Cause detection | macOS unified log and files being written |

## Roadmap

See [ROADMAP.md](ROADMAP.md).

## License

[MIT](LICENSE)

[IP Geolocation by DB-IP](https://db-ip.com), licensed under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
