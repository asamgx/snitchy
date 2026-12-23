# Roadmap

Each milestone should be useful on its own. Order matters more than dates.

## 0. Project setup

- [ ] `cargo init`, formatting, linting and a basic CI check
- [ ] Save sample `nettop` output as test fixtures, with addresses anonymised

## 1. Who: plain CLI

- [ ] Collect per-process traffic from `nettop`
- [ ] `snitchy` prints the top processes with download and upload rates
- [ ] `--json` output
- [ ] Parser tests against the fixtures

## 2. Where: connections

- [ ] List remote addresses and ports per process
- [ ] Group helper processes under their parent app
- [ ] Choose an offline IP database
- [ ] Show network owner and approximate country

## 3. Why: explanations

- [ ] Define a result type: `Known`, `Likely` or `Unknown`, each with evidence
- [ ] First rule: `nsurlsessiond` working for `mobileassetd`, with progress
- [ ] More rules: App Store, software updates, iCloud, Photos, Time Machine
- [ ] `snitchy why <process>`

## 4. TUI

- [ ] Live process table with sorting and filtering
- [ ] Detail pane: connections, cause and evidence
- [ ] Rate sparklines
- [ ] Catppuccin theme

## 5. History

- [ ] Store samples in SQLite, with a retention limit
- [ ] "What used my network in the last hour or day?"

## 6. Release

- [ ] Homebrew tap and crates.io
