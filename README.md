# snitchy

> Your apps talk. Snitchy tells.

A read-only macOS command-line tool and TUI that answers one question:
**what is using my network, and why?**

**Status:** early development. Snitchy can show live which apps are using the
network, where their traffic goes and why. The rest is on the [roadmap](ROADMAP.md).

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
snitchy
```

This opens the live view, which updates every second. Select an app to see its
connections. New ones are marked and closed ones fade before they disappear.

| Key | What it does |
|---|---|
| `↑` `↓` | Select an app or tool |
| `[` `]` | Scroll the connections |
| `/` | Filter by app, IP address, owner or country |
| `s` | Change the sort order |
| `a` | Show or hide idle apps |
| `p` | Pause or resume |
| `q` | Quit |

Each app comes with a reason, and how sure Snitchy is of it:

- **Known**: macOS reported it recently, or it follows directly from the process.
- **Likely**: the evidence is older or indirect.
- **Unknown**: Snitchy has no explanation, and says so.

To ask about one app, run `snitchy why`:

```
$ snitchy why background
macOS background downloads: Transferring Apple Intelligence models, 65% done
  Confidence: Known
  - mobileassetd log: started com.apple.MobileAsset.UAF.FM.GenerativeModels
  - mobileassetd log: 3.7 GB of 5.7 GB
```

macOS only lets administrator accounts read the log these details come from. Other
accounts get a general description of each service instead.

Press `?` in the live view to see every key. You can also click an app or scroll with
the mouse. To select text, hold Shift or Option, depending on your terminal.

Snitchy uses your terminal's own colours and background, including transparency. Press
`t` for the built-in dark and light themes, or start with `--theme dark` or
`--theme light`.

An app marked `!` is worth a look, and Snitchy says why:

- It runs from an unusual place, such as Downloads, a temporary folder or a disk image.
- It has no signature, its signature names no developer known to Apple, or the program
  was changed after it was signed. This is checked for apps, not command-line tools.
- It normally uses only a few networks, and has just used a new one. This needs at least
  three days of history.

These are reasons to check, not a verdict. Many good apps match one of them.

While the live view is open, Snitchy keeps a history on your Mac:

| Command | What it does |
|---|---|
| `snitchy history` | Show how much each app used in the last 24 hours |
| `snitchy history --last 7d` | Look further back, up to 30 days |
| `snitchy history slack` | List the destinations an app used, and when |
| `snitchy history --clear` | Erase the history |
| `snitchy --no-history` | Open the live view without recording |

To print one measurement instead, run `snitchy --connections`:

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
| `--once` | Print one measurement instead of opening the live view |
| `--seconds <N>` | Print one measurement that lasts N seconds instead of 3 |
| `--connections` | Print one measurement with the IP addresses each app talked to |
| `--json` | Print one measurement as JSON |
| `--all` | Include apps and connections that used no data |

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
sent to a lookup service. Snitchy itself only goes online to download that
database, when you accept the offer on first run or use `snitchy update-db`.

The history holds app names, amounts of data, IP addresses and times. It is saved in
`~/Library/Application Support/snitchy`, readable only by your account. Usage is kept
for 30 days and destinations for 90 days after they were last used.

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
