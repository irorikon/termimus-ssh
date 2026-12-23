# Changelog

All notable changes to Termimus (desktop app and self-hosted sync server) are
documented in this file. Full release notes, including contributor credits,
are on [GitHub Releases](https://github.com/termimus/termimus-ssh/releases).

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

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

### Added

- **Russian interface** — choose Русский in Settings → General to use Termimus
  in Russian. The Quick Connect dialog, update notice and lock screen are now
  translated in every language too. (#97)

- **Nested host groups** — groups can now contain subgroups, to any depth.
  Create one with New Group from inside a group or with New Subgroup from a
  group's context menu, and move a group by choosing its Parent Group in
  Edit Group. A breadcrumb shows where you are, host counts include
  subgroups, and searching inside a group also finds hosts in its subgroups.
  (#95, part of #87)

- **Changed host key prompt** — when a server presents a different host key
  than the one you trusted, Termimus now shows both fingerprints and lets you
  trust the new key right away, instead of only an error that sent you to
  Known Hosts. The connection is still refused until you choose; press Retry
  after trusting the new key. (#100)

- **Serial port connections** — connect to serial devices (USB-serial
  adapters, built-in ports) from Quick Connect, in a new entry under Run
  Local Terminal. Clicking the Serial row opens a setup dialog where you
  choose the port and line settings (baud rate, with data bits, parity, stop
  bits and flow control under Advanced options), then click Connect to open
  the device in its own tab like any other session, without replacing the
  connection you are viewing. If the device is unplugged, the session closes
  cleanly instead of hanging.

- **Snippet packages** — snippets can now be organized into named snippet
  packages and nested subpackages, mirroring host groups. Browse packages
  with a breadcrumb, create or rename them from the Snippets page, and pick a
  package when editing a snippet. A snippet assigned to a package is listed
  inside that package instead of at the top level, both on the Snippets page
  and in the terminal sidebar; searching still covers every package and
  subpackage. Packages use the same group-card style as host groups, and the
  top level no longer shows an empty hint while packages are listed there.
  Snippet packages, their nesting, and package deletions sync through the
  encrypted backup and self-hosted relay like the rest of your data.

- **Import hosts from a file** — Hosts → Import adds many hosts at once from
  a CSV file, a plain list with one `user@host:port` per line, or your
  `~/.ssh/config` (Host aliases with HostName, User, Port and ProxyJump). A preview
  shows every row first, missing groups (such as `Prod/DB`) are created, and
  hosts that already exist can be skipped or updated. Passwords are never
  imported (you are asked for them when connecting); keys are linked by their Keychain name. A CSV template with
  examples can be downloaded from the dialog. (#102, part of #87)

### Changed

- **Deleting a group** now moves its hosts and subgroups up to the parent
  group instead of to Ungrouped.
- **Smarter keyword highlighting** — timestamps and code like `std::vec` are
  no longer mistaken for IP addresses, plural and past forms ("errors",
  "failed") are recognized, and Cisco-style MAC addresses (`001a.2b3c.4d5e`)
  are highlighted. Highlighting keeps up with continuous output and stays
  aligned on wrapped lines and wide characters. Text a program already
  colored is left as is, and full-screen apps like vim and htop are not
  highlighted (both configurable in Settings → Terminal & Theme). A rule that
  repeatedly takes too long is paused instead of slowing the app, and
  Settings marks it with a Resume button; Settings also says when
  highlighting cannot run at all. (#93)
- **Hosts without a saved password** — a host set to Password login with
  the password field left empty, such as an imported host, no longer fails
  with "No password configured". Like `ssh user@host`, Termimus uses your SSH
  agent if one is running and otherwise asks for the password (or 2FA code)
  when connecting, for terminals, SFTP, tunnels and jump hosts. Clearing the
  password of a saved host now removes it. (#108, part of #87)

### Fixed

- **Tab names with terminal titles** — with "Use terminal-set title as tab
  name" on, tabs no longer switch to the shell's own `user@host: folder` title,
  which only repeated the host name; they keep your host or workspace name and
  take over a title only when a program sets one (vim, tmux, a build script,
  …).
- **macOS: connections to local network hosts** — Termimus now asks for the
  macOS Local Network permission, so SSH, SFTP and tunnels to LAN hosts no
  longer fail with "No route to host" (error 65) when the app is opened from
  Finder or the Dock. If the permission is denied, the error now explains
  where to allow it. (#80, part of #71)
- **High CPU usage while idle** — the pulsing "vault unlocked" and update
  indicators in the sidebar kept the app redrawing continuously, even with
  nothing open. They are now static. (#88)
- **Prompts with emoji** — the terminal now uses the same character widths as
  remote shells, so prompts containing emoji such as ⚡ (zsh's agnoster theme
  as root) no longer shift the cursor or garble line editing. (#90)
- **IP highlighting** — clock times like `14:41:16` are no longer highlighted
  as IPv6 addresses. (#89)
- **Quick Connect to unsaved hosts** — typing an address such as
  `user@203.0.113.10` or `[2001:db8::1]:2222` in Quick Connect now connects
  instead of failing with "Host not found". Termimus uses your SSH agent if
  one is running and otherwise asks for the password. (#99, closes #94)
- **SFTP browser on Windows: other drives** — the local pane now has a drive
  picker next to the path, so you can browse and transfer files on D:, USB
  sticks and mapped network drives instead of only C:. Going up now stops at
  the root of the current drive. (#107, closes #103)
- **Copying from terminal apps over SSH** — full-screen apps such as OpenCode,
  vim and tmux can now put text on your clipboard from the remote session, so
  choosing Copy inside the app actually reaches your computer. (#106, closes #104)
- **Shift+Enter in terminal apps over SSH** — pressing Shift+Enter (and
  Ctrl+Enter or Alt+Enter) inside apps like OpenCode now inserts a new line
  instead of submitting the prompt, the same way it does in dedicated
  terminals. (#106, closes #105)

### Security

- **Dependency updates** — updated the SSH library and its RSA
  implementation to fix a timing side channel that could leak RSA private
  key material (Marvin Attack), and updated a cookie library used by the app
  framework.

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

[Unreleased]: https://github.com/termimus/termimus-ssh/compare/v0.10.1...HEAD
[0.10.1]: https://github.com/termimus/termimus-ssh/compare/v0.10.0...v0.10.1
[0.10.0]: https://github.com/termimus/termimus-ssh/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/termimus/termimus-ssh/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/termimus/termimus-ssh/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/termimus/termimus-ssh/compare/v0.6.2...v0.7.0
[0.6.2]: https://github.com/termimus/termimus-ssh/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/termimus/termimus-ssh/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/termimus/termimus-ssh/compare/v0.5.1...v0.6.0
