# Roadmap

**The goal:** open Snitchy and see within seconds which apps on your Mac are using
the network, how much, where the traffic goes and why.

Each milestone should be useful on its own. Order matters more than dates.

## 0. Project setup

- [x] Cargo project, formatting, linting and CI
- [x] Anonymised `nettop` samples as test fixtures

## 1. Which app

- [x] Stream live traffic from `nettop`
- [x] Find the real app behind each process
- [x] Merge an app's own helpers into it
- [x] Show separate tools under the app they run in, such as `curl` under a terminal
- [x] Name the script behind generic tools such as `node` and `python`
- [x] Give common macOS services plain names
- [x] `snitchy` prints the top apps with download and upload rates
- [x] `--json` output

## 2. Where

- [x] List remote IP addresses and ports per app
- [x] Show the network owner and country from an offline database
- [x] Command to download or update that database
- [ ] Detect VPNs, avoid double counting and say when a destination is hidden

## 3. Live view

- [x] Live app list with sub-items, sorting and filtering
- [x] Detail view: processes, connections, owners and countries
- [x] Rate sparklines
- [x] Catppuccin theme

## 4. Why

- [x] Mark each cause as `Known`, `Likely` or `Unknown`, with its evidence
- [x] Explain macOS background downloads, with progress where available
- [x] Explain App Store installs and updates
- [x] Show the cause in the live view and with `snitchy why <app>`
- [ ] Confirm the macOS update and Time Machine explanations against real runs
- [ ] Name the app behind iCloud and Photos traffic, if macOS reveals it

## 5. History

- [x] Record usage locally while Snitchy is open, with a retention limit
- [x] Show which apps used the network over a chosen period
- [x] Remember which destinations each app has used before

## 6. Worth a look

- [x] Point out unsigned apps, unusual file locations and first-time destinations
- [x] Always show the reasons, and never label an app malicious

## 7. Design pass

- [x] Review the layout, including narrow windows and a side-by-side view
- [x] Improve colours and contrast, and add a light theme
- [x] Show process names in the detail view
- [x] Add a help screen, mouse support and smoother scrolling
- [x] Review labels, empty screens and error messages
- [x] Offer to download the country data on first run

## 8. Release

- [ ] First release on GitHub, with a ready-to-run download
- [ ] Sign the app so macOS opens it after a browser download
- [ ] Homebrew tap and crates.io
- [ ] Support for more macOS versions
