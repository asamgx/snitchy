<div align="center">

<h1><img src="assets/banner.png" width="850" alt="snitchy: Your apps talk. Snitchy tells."></h1>

See which app is using your Mac's network, where the traffic goes, and why.

[![CI](https://github.com/asamgx/snitchy/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/asamgx/snitchy/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![macOS 27](https://img.shields.io/badge/macOS-27-black.svg)
![No sudo needed](https://img.shields.io/badge/sudo-not%20needed-brightgreen.svg)

[Install](#install) · [Tour](#tour) · [Commands](#commands) · [Privacy](#privacy) · [Roadmap](ROADMAP.md)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="assets/live-light.png">
  <img src="assets/live-dark.png" width="850" alt="Snitchy's live view. A list of apps with their speeds and countries, and below it the reason macOS is downloading: Apple Intelligence models, 66% done.">
</picture>

</div>

## What it does

Your Mac is downloading at 5 MB/s. Other tools say it's `nsurlsessiond`. That's true, but
it doesn't help: `nsurlsessiond` downloads things on behalf of other apps.

Snitchy gives you the useful answer:

> **macOS background downloads:** Transferring Apple Intelligence models, 66% done

For everything on your network, it answers three questions:

| | |
|---|---|
| **Who?** | The app you know, not a process name. Helpers are merged into their app, and tools you run in a terminal appear underneath it. |
| **Where?** | Every IP address, who owns it and which country it's in. |
| **Why?** | A plain reason with its evidence, marked Known, Likely or Unknown. Snitchy says "unknown" rather than guess. |

It's read-only, needs no `sudo` and has no account. It never looks up your connections
online.

## Tour

<img src="assets/demo.gif" width="850" alt="Moving through the live view: selecting apps and terminal tools, opening an app worth a look, and filtering the list.">

<sub>The images show the real interface with example data.</sub>

### See what's worth a look

An app marked `!` deserves a second glance, and Snitchy always says why.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="assets/worth-a-look-light.png">
  <img src="assets/worth-a-look-dark.png" width="850" alt="An example app called Menu Weather, marked because it runs from the Downloads folder and has connected to a network it has not used before.">
</picture>

It checks for three things:

- **Where it runs from:** Downloads, the Trash, a temporary or shared folder, a disk image
  or an external drive.
- **Who made it:** no signature, a signature that names no developer known to Apple, or a
  program changed after it was signed. This covers apps, not command-line tools.
- **Where it connects:** an app that normally sticks to a few networks has used a new one.
  This needs at least three days of history.

These are reasons to check, not a verdict. Many good apps match one of them.

### Ask why

```console
$ snitchy why background
macOS background downloads: Transferring Apple Intelligence models, 66% done
  Confidence: Known
  - mobileassetd log: started com.apple.MobileAsset.UAF.FM.GenerativeModels
  - mobileassetd log: 3.7 GB of 5.7 GB
```

### Look back

While the live view is open, Snitchy keeps a history on your Mac.

```console
$ snitchy history --last 7d
App                Down          Up
Ghostty          3.4 GB     81.2 MB
  └ git          3.1 GB     12.6 MB
  └ curl       204.8 MB      1.1 MB
Spotify        912.3 MB      8.7 MB
```

`snitchy history spotify` lists the addresses an app has used, with the first and last time.

## Install

You need **macOS 27** on a Mac with Apple silicon. Paste this into your terminal:

```bash
mkdir -p ~/.local/bin
curl -fsSL https://github.com/asamgx/snitchy/releases/latest/download/snitchy-macos-arm64.tar.gz | tar -xz -C ~/.local/bin snitchy
~/.local/bin/snitchy
```

To start it with just `snitchy`, make sure `~/.local/bin` is in your `PATH`. To update, run the
same commands again. The [releases page](https://github.com/asamgx/snitchy/releases) also has a
checksum for each download.

<details>
<summary>Build it yourself</summary>

You need [Rust](https://rustup.rs) 1.100 or newer. If yours is older, run `rustup update stable`
first.

```bash
git clone https://github.com/asamgx/snitchy
cd snitchy
make install
```

`make uninstall` removes it again and keeps your history.

</details>

<details>
<summary>macOS says it can't be opened?</summary>

Snitchy isn't signed with an Apple developer certificate yet, so macOS blocks it if you download
it in a browser. Use the command above instead, or build it yourself.

</details>

On first run, Snitchy offers to download free country and network data, about 20 MB. Without
it you still see apps and IP addresses.

## Commands

| Command | What it does |
|---|---|
| `snitchy` | Open the live view |
| `snitchy why <app>` | Explain why an app is using the network |
| `snitchy history` | Show what each app used in the last 24 hours |
| `snitchy history --last 7d` | Look further back, up to 30 days |
| `snitchy history <app>` | List the addresses an app has used |
| `snitchy history --clear` | Erase the history |
| `snitchy update-db` | Refresh the country and network data. Once a month is plenty |

### Keys

| Key | What it does |
|---|---|
| `↑` `↓` | Select an app or tool |
| `[` `]` | Scroll the connections |
| `/` | Filter by app, address, owner or country |
| `s` | Change the order |
| `a` | Show or hide idle apps |
| `p` | Pause or resume |
| `t` | Switch colours: your terminal's, dark or light |
| `?` | Help |
| `q` | Quit |

You can also click an app or scroll with the mouse. To select text, hold Shift or Option,
depending on your terminal.

### Scripts

Print a single measurement instead of opening the live view:

| Option | What it does |
|---|---|
| `--once` | Measure for 3 seconds |
| `--seconds <N>` | Measure for N seconds |
| `--connections` | Include the address of each connection |
| `--json` | Print JSON, with causes and anything worth a look |
| `--all` | Include apps that used no data |

For example, list the apps worth a look with [`jq`](https://jqlang.org):

```bash
snitchy --json --all | jq '.apps[] | select(.worth_a_look != []) | {name, worth_a_look}'
```

Two more options change the live view: `--theme dark` or `--theme light` sets the colours, and
`--no-history` stops recording.

## How it works

Snitchy combines what macOS already knows:

| Question | Source |
|---|---|
| How much data, and to which address? | Apple's `nettop` |
| Which app does this process belong to? | macOS's own record of the responsible app, then the parent processes |
| Who owns the address, and where is it? | An offline [DB-IP](https://db-ip.com) database |
| Why is this happening? | The macOS log and Time Machine's status |
| Who made this app? | Apple's `codesign` |

It's written in Rust with [Ratatui](https://ratatui.rs).

## Privacy

- **Nothing about you leaves your Mac.** Addresses are looked up in an offline database.
- **One kind of download.** Snitchy only goes online to fetch that database, when you accept the
  offer on first run or use `snitchy update-db`.
- **It only looks.** Snitchy never blocks traffic, stops apps or changes settings.
- **The history is yours.** It holds app names, amounts of data, addresses and times, in
  `~/Library/Application Support/snitchy`, readable only by your account. Usage is kept for 30
  days, and addresses for 90 days after their last use.
- **Terminal tools show a script name at most,** never the full command, which can contain
  passwords.

## Good to know

- **An app's own traffic:** macOS doesn't record what it's for, so Snitchy can say that Slack
  is using the network, but not what Slack is doing.
- **iCloud:** macOS doesn't say which app is syncing, so neither does Snitchy.
- **Countries are approximate.** Large services often answer from a server near you.
- **VPNs** hide what their own connections carry.
- **Standard accounts:** macOS only lets administrators read the log. Other accounts get a
  general description of each service instead.
- **Early days:** the macOS update, Time Machine and VPN features haven't been tested much yet.

Snitchy isn't a firewall or a malware scanner, doesn't look inside your traffic, can't tell
browser tabs apart, and doesn't run in the background.

## Contributing

Bug reports and ideas are welcome in [issues](https://github.com/asamgx/snitchy/issues).
Remove IP addresses and host names you don't want to share before posting output. See the
[roadmap](ROADMAP.md) for what's planned.

```bash
make run     # run from source
make check   # run every check before opening a pull request
make         # list all commands
```

## License

[MIT](LICENSE). IP data: [IP Geolocation by DB-IP](https://db-ip.com), licensed under
[CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
