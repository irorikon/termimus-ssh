# Changelog

All notable changes to Termimus (desktop app and self-hosted sync server) are
documented in this file. Full release notes, including contributor credits,
are on [GitHub Releases](https://github.com/termimus/termimus-ssh/releases).

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Changed

- **Highlight colors come from the terminal palette** — each kind of highlighted text now uses the same ANSI colour in every theme (errors red, warnings yellow, success green, info blue, debug magenta, IP addresses cyan, MAC addresses bright cyan, the shell prompt the theme's bold green) instead of a separately picked colour. Errors, IPs and prompts now match the colours the terminal itself prints, and a few themes no longer use an unrelated accent (the blue prompt in One Dark, the cyan prompt in Nord, the pink prompt in Dracula, for example).
- **Settings preview uses the real highlighting rules** — the theme preview now colours its sample lines with the same rules, on/off switch and per-rule toggles as the live terminal, including IPv6 and MAC addresses and the shell prompt, instead of a fixed hand-coloured sample that could not stay in sync with the terminal.

### Removed

- **Outdated snippet hint** — the notice telling you to connect a server before snippets can be sent to the shell is gone. The Snippets page can run a snippet by picking an open terminal or a saved host (connecting on demand) or through a local terminal, so the hint no longer matched what the app does; the snippets side panel now only shows a short "No Active Session" status when nothing is connected.

### Fixed

- **Theme colors on the shell prompt** — the `user@host` prompt in a live terminal now takes the theme color for commands, so it looks the same as in the Settings preview. Previously the preview colored the prompt but the terminal left it in the default text color.
- **Theme changes reach remounted terminals** — a terminal that was rebuilt while it sat in the background (for example after moving its tab to another pane while you were in Settings) now picks up the current theme, font and highlight colors when it comes back instead of showing the old ones.
- **Local terminal starts a login shell** — the local terminal now launches your shell the way the system terminal does, so its startup files (`~/.zprofile`, `~/.profile`, …) are loaded. Commands installed outside the default system paths, such as Homebrew's `brew`, now work in the local terminal with Termimus opened from the Dock or Finder instead of reporting "command not found".
- **Serial terminal typing and closing** — keystrokes in a serial-port tab now reach the device within a few milliseconds instead of stalling for a fraction of a second or more, and outgoing data no longer waits behind incoming data from the device. Closing a serial tab releases the port right away, so the device can be opened again immediately and the app no longer holds it open after the tab is gone.
- **Local terminal typing and closing** — typing in the local terminal is no longer held up when a program running there stops reading its input, and closing a local terminal tab finishes right away instead of waiting for that program, so other tabs keep responding.
- **SSH terminal freezing while input is backed up** — if the remote program stops reading its input (a paused pager, a very large paste), the terminal now keeps displaying output as it arrives and delivers the queued input as soon as the program reads again, instead of going silent until then.
- **Closing an SSH tab on a dead connection** — closing a tab whose connection has gone quiet (a sleeping laptop, a dropped VPN) no longer stalls typing and resizing in your other SSH tabs, and the tab closes promptly instead of waiting on the network.

## [0.10.2] - 2026-12-24

### Added

- **Vault encryption switch** — Settings → Security & Vault now has a Vault Encryption toggle. When it is on, the vault works as before: master password, unlock/lock, auto-lock, OS keyring and biometrics. When it is off, Termimus needs no vault password and stores saved credentials unencrypted on this device; lock/unlock, auto-lock, keyring and biometrics are disabled, and exporting a backup requires a passphrase. Turning it off decrypts existing credentials after a confirmation warning; turning it back on asks for a new master password and re-encrypts everything. On first launch and after resetting the vault, a muted “Skip encryption” option below Create Vault lets you start without a master password. Sync encryption stays independent of this switch.

### Changed

- **Sync snapshot format (update all devices)** — sync no longer depends on the local vault key: the snapshot is encrypted only with the End-to-End Encryption Password, and credentials are re-encoded for each device's own vault mode. Older clients cannot read a snapshot pushed by this version, so update every device that shares a relay before syncing; a new client can still read older snapshots when their vault matches.
- **Version moved to Settings** — the app version is no longer shown in the sidebar footer; see it under Settings → General, where update checks also live.
- **Compact snippet list** — the snippets panel now lists each snippet as a
  compact row (title plus a one-line command preview), with Run and Paste
  buttons that appear on hover and a right-click menu (Run, Edit, Run in All
  Tabs, Paste, Copy, Delete). Paste types the command into the terminal
  without running it, so you can review or edit it before pressing Enter.
- **Pick where a snippet runs** — on the Snippets page, clicking Run now asks
  for a target instead of always using the focused terminal: choose one of the
  open terminal sessions, or a saved host to connect to and run on. When
  nothing is open yet, picking a host connects first and then runs the command.
  The terminal side panel keeps its direct behaviour: Run executes in the
  current session, Run in All Tabs still broadcasts, and Paste still targets
  the current terminal. The snippet editor and package picker now use the same
  field styling as the other dialogs.

### Removed

- **Ko-fi support links** — the Ko-fi buttons in the sidebar and in Settings → General are gone, and the README no longer asks for donations.

### Fixed

- **Sync independent of vault encryption** — sync encryption is now fully separate from the local vault switch. The snapshot is assembled as plaintext in memory, encrypted with the End-to-End Encryption Password alone (Argon2id + AES-256-GCM), and pulled credentials are re-encoded for this device's own vault mode without changing the vault switch or pausing on vault-key differences. Devices with vault encryption on or off, independent vaults, and changed master passwords can sync in both directions again.
- **No more macOS Keychain prompts from sync** — the sync auth token and end-to-end encryption password now live in a sync-owned encrypted file under the app config directory, independent of both the vault key and the OS keyring. Vault re-keying, encryption on/off, and reset no longer touch sync credentials; saved sync credentials from the old Keychain entry are not migrated and need to be entered once after updating. Touch ID unlock also reads the saved vault key once instead of twice, and a normal unlock no longer rewrites the keyring entry.
- **Clean snippet commands on save** — saving a snippet now removes leading
  whitespace (for example indentation picked up from a pasted block), and any
  trailing spaces or tabs are reduced to a single space.

## [0.10.1] - 2026-12-23

- **Russian interface**, plus translations for Quick Connect, update notice and lock screen. (#97)
- **Nested host groups and snippet packages** — organize hosts and snippets with recursive groups, breadcrumbs and search. (#95, part of #87)
- **Serial port connections** — open USB-serial and built-in serial devices in their own terminal tab.
- **Import hosts from a file** — CSV, plain `user@host:port` lists, or `~/.ssh/config` with preview, group creation, and skip/update options. (#102, part of #87)
- **Changed host key prompt** — compare old and new fingerprints and trust the new key in place. (#100)
- **Smarter keyword highlighting** — fewer false IP matches, better plural/MAC detection, wrapped-line alignment, and configurable behavior. (#93)
- **Security** — updated the SSH library's RSA implementation and a cookie library.

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.10.1)

## [0.10.0] - 2026-11-26

- **SSH agent authentication and Windows Hello** — use a key held by your
  local SSH agent (including Bitwarden Desktop), and unlock the vault with
  fingerprint, face, or PIN on Windows. (#78, #79)
- **Copilot history per host and follow-up questions** — each host keeps its
  own conversation, answers render as Markdown with Copy / Insert / Run, and
  "Follow up" carries the previous answer into the next question. (#81, #83)
- **Snippet tags, key generation, and unified pages** — filter snippets by
  tag, generate Ed25519/RSA/ECDSA keys from the credential modal, and browse
  Keychain, Snippets, Tunnels, and Workspaces with one shared header and card
  layout. (#50, #52, #53, #54)
- **Terminal conveniences** — terminal-set (OSC) titles, select-to-copy and
  right-click-to-paste toggles. (#58, #69)
- **Error boundaries** — a crash in one view shows a recoverable error screen
  instead of blanking the whole window. (#47)
- **Old SSH servers** — routers, switches, and Dropbear/vendor servers that
  only offer older key exchange, AES-CBC, or SHA-1 MACs now connect. (#74,
  closes #32)
- **Reliability and safety** — tunnel stop/half-close fixes, resilient live
  sync, vault-mismatch handling for backups and sync, atomic Replace All
  imports, safer deletes, and workspace/overlay fixes. (#46, #48, #49, #54,
  #65, #66, #73, #75, #76, #77)

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.10.0)

## [0.9.0] - 2026-11-12

- **AI Terminal Copilot (bring your own key)** — OpenAI-compatible,
  Anthropic, or local Ollama providers; natural language → shell command
  (`Alt+I` / `⌘I` or inline `# prompt`) and error explanations. Commands are
  never auto-executed and secrets are redacted. (#38, #43)
- **Keyboard-interactive 2FA** for terminal, SFTP, and tunnels. (#40,
  closes #39)
- **Remote (`-R`) and dynamic SOCKS5 (`-D`) port forwarding**, with a new
  tunnel setup flow. (#34, #44, closes #31)
- **Cloud-to-cloud SFTP transfers** between two saved hosts. (#36)
- **Simplified Chinese (`zh`)** UI language. (#35, closes #25)
- **Security** — russh 0.50 → 0.65 (22 advisories, including pre-auth DoS)
  and other dependency updates; terminal and SFTP sessions reject
  server-opened forwarded channels. (#41, #44)

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.9.0)

## [0.8.0] - 2026-10-31

- **Internationalization** — full English and Bahasa Indonesia UI, with a
  language switcher in Settings → General. (#28)
- **App lock screen** — lock the app from the header padlock. (#21, #26)
- **Offline Nerd Font / Powerline symbols** for p10k, starship, and similar
  prompts. (#27, #29)
- **SFTP polish** — searchable host select, duplicate-file conflict dialog,
  and byte-based transfer progress. (#22)
- **Split and duplicate for local terminal sessions**. (#30)
- **Security hardening** — SFTP download path traversal protection, TOFU
  fails closed, sync secrets in the OS keyring, strict CSP, local shells
  limited to `/etc/shells`, and the sync server requires an auth token by
  default. (#24)
- Closing a tab aborts its in-flight SSH connect and cleans up jump hosts.
  (#20)

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.8.0)

## [0.7.0] - 2026-10-09

- **SFTP multi-select and recursive bulk transfers**, inline filter, and
  virtualized lists for very large directories. (#19)
- **SSH keepalives** at TCP and protocol level, so idle sessions and tunnels
  behind NAT or firewalls no longer freeze or drop. (#18)
- **Persistent Home tab** (`Alt+H`) and distraction-free terminal layout.
- Instant tab switching — terminal tabs stay mounted in the background.

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.7.0)

## [0.6.2] - 2026-10-02

- Fixed dropdowns being clipped inside scrollable lists.
- Fixed the sync Server URL field making `http://` impossible to type.

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.6.2)

## [0.6.1] - 2026-10-02

- Fixed sync to plain-HTTP relays (e.g. LAN IPs) failing with
  `TypeError: Load failed` on Linux; relay requests now go through the Rust
  backend.
- Sync status badge shows accurate states (Ready, Syncing, Connected,
  Connection error) and checks the relay when the tab opens.

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.6.1)

## [0.6.0] - 2026-10-02

- **Local terminal (PTY)** — run local shells alongside SSH sessions, with
  split panes, broadcast, and snippets. (#13)
- **Touch ID vault unlock** on macOS. (#11)
- **Terminal themes**, font controls, and keyword highlighting; fonts are
  bundled offline. (#5)
- **Workspace presets stored in SQLite**, included in backups and sync. (#4)
- Vault usability: cancellable unlock prompt, silent manual lock, and an
  unlock prompt when connecting while locked. (#14)
- Sync: last-write-wins for folders and debounced auto-push. (#7)
- macOS fullscreen and `F11` / `Cmd+Ctrl+F` shortcuts. (#9)

[Full release notes](https://github.com/termimus/termimus-ssh/releases/tag/v0.6.0)

## Pre-releases (0.1.0 – 0.5.1)

Early development builds, summarized. See
[GitHub Releases](https://github.com/termimus/termimus-ssh/releases) for
details.

- **0.5.1** (2026-09-30) — SSH ProxyJump / bastion hosts, terminal search
  (`Ctrl+F`), redesigned tab bar with middle-click close, compact host list
  view, duplicate host, Linux distro auto-detection, throttled background
  ping.
- **0.4.7** (2026-09-30) — lower typing latency (`TCP_NODELAY`, zero-delay
  echo with burst coalescing).
- **0.4.6** (2026-09-30) — fixed splitting a new session into an existing
  split layout; workspace name shown on the tab.
- **0.4.5** (2026-09-30) — fixed pasting from other apps on Linux;
  responsive header tab row.
- **0.4.4** (2026-09-29) — fewer terminal re-renders, batched SSH output,
  fixed pane-switch flash.
- **0.4.3** (2026-09-28) — update checker, redesigned connection progress
  overlay, SSH connect reliability fixes.
- **0.4.2** (2026-09-28) — snippet sidebar and sync, terminal shortcuts,
  context menus across the app.
- **0.3.0** (2026-09-28) — self-hosted sync overhaul: restore from sync,
  deletion sync, live sync heartbeat, enforced E2EE, atomic master password
  change.
- **0.2.1** (2026-09-24) — multi-server workspaces with split layout
  presets, input broadcast, tab reordering.
- **0.1.0 / 0.1.1** (2026-09-23) — initial release: SSH terminal, SFTP,
  encrypted keychain, port forwarding, snippets, optional self-hosted sync.

[Unreleased]: https://github.com/termimus/termimus-ssh/compare/v0.10.2...HEAD
[0.10.2]: https://github.com/termimus/termimus-ssh/compare/v0.10.1...v0.10.2
[0.10.1]: https://github.com/termimus/termimus-ssh/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/termimus/termimus-ssh/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/termimus/termimus-ssh/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/termimus/termimus-ssh/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/termimus/termimus-ssh/compare/v0.6.2...v0.7.0
[0.6.2]: https://github.com/termimus/termimus-ssh/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/termimus/termimus-ssh/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/termimus/termimus-ssh/compare/v0.5.1...v0.6.0
