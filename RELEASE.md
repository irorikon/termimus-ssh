# Release Guide

This document defines the standards, rules, and step-by-step procedures for publishing a new release of the **Termimus** desktop app and the **Sync Server** container image.

---

## 1. Versioning Standard (Semantic Versioning)

Termimus follows the **SemVer (`vMAJOR.MINOR.PATCH`)** standard:

| Change Type | Version Bump | Example | When to Use |
|---|---|---|---|
| Breaking change | MAJOR | `v2.0.0` | Database schema migration, encryption format changes, API removal |
| New feature | MINOR | `v0.2.0` | Adding a new view, new Tauri command, new sync protocol feature |
| Bug fix / patch | PATCH | `v0.1.2` | UI fix, crash fix, security patch, placeholder text |

> ⚠️ **Golden Rule**: All release tags **must** be prefixed with a lowercase **`v`** (e.g. `v0.1.1`, not `0.1.1`).

---

## 2. Pre-Release Checklist (Required Before Tagging)

Before creating a Git release tag, verify that the version number is **identical in all 6 files**:

### Files to Update

**`package.json`**
```json
"version": "X.Y.Z"
```

**`src-tauri/Cargo.toml`**
```toml
[package]
version = "X.Y.Z"
```

**`src-tauri/tauri.conf.json`**
```json
"version": "X.Y.Z"
```

**`src/stores/useUpdateStore.ts`**
```ts
currentVersion: "X.Y.Z",
```

**`server/internal/handlers/handlers.go`** — the `version` field of the `/health` response:
```go
"version": "X.Y.Z",
```

**`README.md`** — update the header subtitle, the version badge and the component version table:
```markdown
A modern, self-hosted Termius alternative for Linux, macOS, and Windows · <strong>vX.Y.Z</strong>

![version](https://img.shields.io/badge/release-vX.Y.Z-...)

| Desktop Client | `vX.Y.Z` |
| Sync Server    | `vX.Y.Z` |
```

### Local Build Verification

Run these commands before tagging to confirm there are no compilation errors:

```bash
# 1. Rust backend check
cd src-tauri && cargo check && cd ..

# 2. Frontend TypeScript + Vite build
bun run build

# 3. Go sync server build
cd server && go build ./... && cd ..
```

All three must pass with zero errors before proceeding.

---

## 3. Release Procedure

### Step 1 — Commit & Push to `main`

Ensure the working tree is clean and all version bump commits are on `main`:

```bash
git checkout main
git add .
git commit -m "chore: bump version to X.Y.Z"
git push origin main
```

### Step 2 — Create & Push the Git Tag

Create an annotated tag with a short feature summary, then push it to GitHub:

```bash
git tag -a vX.Y.Z -m "Termimus vX.Y.Z: <short description>"
git push origin vX.Y.Z
```

> ✅ Pushing a tag is what triggers the automated CI/CD builds. Do not push the tag before all version files are synced.

---

## 4. Automated CI/CD (What Happens After Pushing a Tag)

Two GitHub Actions workflows run automatically and in parallel:

### A. Desktop App Build (`.github/workflows/release.yml`)

Three virtual machines run simultaneously using `tauri-apps/tauri-action@v1` (Node.js 22) on this fork. The two macOS rows stay commented out in the matrix: this GitHub account has no macOS runner minutes, so a `macos-latest` job only queues for 15 minutes and is then cancelled — the macOS installers are built locally instead (see "macOS build (local)" below).

| Runner | Tauri Args | Output Artifacts |
|---|---|---|
| `ubuntu-22.04` | `--bundles deb,rpm,appimage` | x64 `.deb` (Debian/Ubuntu) · `.rpm` (Fedora/openSUSE) · `.AppImage` (portable, most distros) |
| `ubuntu-22.04-arm` | `--bundles deb,rpm,appimage` | The same three formats for ARM64 |
| `windows-latest` | `--bundles msi,nsis` | `.msi` (Windows Installer) · `.exe` (NSIS setup executable) |
| `macos-latest` (commented out) | `--target aarch64-apple-darwin` | `Termimus_X.Y.Z_aarch64.dmg` — Apple Silicon build |
| `macos-latest` (commented out) | `--target universal-apple-darwin` | `Termimus_X.Y.Z_universal.dmg` — Universal binary (Intel `x86_64` + Apple Silicon `arm64`) |

> **macOS builds:** both `.dmg` files are ad-hoc signed (`bundle.macOS.signingIdentity: "-"` in `src-tauri/tauri.conf.json`), so macOS does not report the app as damaged, but they are not signed with a Developer ID and not notarized — the first launch needs right-click → Open (see the macOS note in `README.md`).

> **Updater artifacts:** every row passes `--config src-tauri/tauri.release.conf.json` (`bundle.createUpdaterArtifacts: true`) and the workflow passes the secrets `TAURI_SIGNING_PRIVATE_KEY` / `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`, so Tauri also builds the files the in-app updater downloads, each with a `.sig`: `Termimus_X.Y.Z_amd64.AppImage.tar.gz` / `Termimus_X.Y.Z_aarch64.AppImage.tar.gz` on Linux, the NSIS setup executable on Windows, and `Termimus_X.Y.Z_aarch64.app.tar.gz` / `Termimus_X.Y.Z_universal.app.tar.gz` from the local macOS build. `tauri-action` writes `latest.json` into the draft release and merges the platforms of every row.

> ⏳ Estimated build time: **12–20 minutes** (native Rust compilation on each platform).

**In-app updates.** The in-app updater reads `latest.json` from `https://github.com/irorikon/termimus-ssh/releases/latest/download/latest.json` and checks every download against `plugins.updater.pubkey` in `src-tauri/tauri.conf.json` — this fork's own key, generated with `bunx tauri signer generate`. `plugins.updater.requireSignedVersion` is on, so each signature also carries the version it was built for (`tauri build` adds it; `tauri signer sign` needs `--app-version`).

- The private key and its password live in the repository secrets `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; the public half is `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`.
- **Keep a backup of the key and its password outside GitHub.** Installed apps only accept updates signed with it: if it is lost, every user has to install the next release by hand (and a new key means one manual install for everyone).
- Local build steps that export the same two environment variables sign their output too; without them the build is unsigned (no `.sig`), so it cannot serve as an in-app update.
- Builds released before the fork had its own key (0.10.x, and any 0.11.0 build that still carried upstream's `pubkey`) verify against upstream's key, so they need one last manual install of the first properly signed release.

#### macOS build (local)

Run on an Apple Silicon Mac with Node, the Rust toolchain and both macOS targets (`rustup target add aarch64-apple-darwin x86_64-apple-darwin`), from the repository root:

```bash
export TAURI_SIGNING_PRIVATE_KEY="$(cat ~/.config/termimus-release/updater.key)"
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$(cat ~/.config/termimus-release/updater.password)"

# Apple Silicon
npx tauri build --target aarch64-apple-darwin --bundles app,dmg \
  --config src-tauri/tauri.release.conf.json

# Universal (Intel + Apple Silicon)
npx tauri build --target universal-apple-darwin --bundles app,dmg \
  --config src-tauri/tauri.release.conf.json
```

`--config src-tauri/tauri.release.conf.json` turns on the updater artifacts; the two exported variables sign them. If `bun` is not installed, add `--config '{"build":{"beforeBuildCommand":"npm run build"}}'` (the default command is `bun run build`).

Results under `src-tauri/target/<target>/release/bundle/` (each build overwrites `macos/`, so upload each target before building the next):

| Local file | Upload as | Notes |
|---|---|---|
| `dmg/Termimus_X.Y.Z_aarch64.dmg` | `Termimus_X.Y.Z_aarch64.dmg` | Apple Silicon installer |
| `dmg/Termimus_X.Y.Z_universal.dmg` | `Termimus_X.Y.Z_universal.dmg` | Intel + Apple Silicon installer |
| `macos/Termimus.app.tar.gz` (aarch64 build) | `Termimus_X.Y.Z_aarch64.app.tar.gz` | updater bundle |
| `macos/Termimus.app.tar.gz.sig` (aarch64 build) | `Termimus_X.Y.Z_aarch64.app.tar.gz.sig` | its signature |
| `macos/Termimus.app.tar.gz` (universal build) | `Termimus_X.Y.Z_universal.app.tar.gz` | updater bundle — the file `install/install.sh` installs on macOS |
| `macos/Termimus.app.tar.gz.sig` (universal build) | `Termimus_X.Y.Z_universal.app.tar.gz.sig` | its signature |

Then download `latest.json` from the draft release, add the two macOS platforms, and upload it back (the file the CI wrote only has Linux and Windows — `platforms` entries hold `signature` = the `.sig` file's text and `url` = the release download link):

```json
"darwin-aarch64": {
  "signature": "<contents of Termimus_X.Y.Z_aarch64.app.tar.gz.sig>",
  "url": "https://github.com/irorikon/termimus-ssh/releases/latest/download/Termimus_X.Y.Z_aarch64.app.tar.gz"
},
"darwin-x86_64": {
  "signature": "<contents of Termimus_X.Y.Z_universal.app.tar.gz.sig>",
  "url": "https://github.com/irorikon/termimus-ssh/releases/latest/download/Termimus_X.Y.Z_universal.app.tar.gz"
}
```

> CI re-uploads `latest.json` on every run and merges the platforms already in the release, so macOS entries survive a re-run once they are in the draft asset.

### B. Docker Image Build (`.github/workflows/docker.yml`)
Builds a multi-architecture container (`linux/amd64` + `linux/arm64`) for the Go sync server and publishes to GitHub Container Registry:

| Tag | Description |
|---|---|
| `:vX.Y.Z` | Exact version tag (permanent, safe for production pinning) |
| `:X.Y` | Minor version alias |
| `:latest` | Always points to the latest stable release |
| `:edge` | Built from every `main` branch push (not from tags) |

> ⏳ Estimated build time: **1–3 minutes**.

---

## 5. Publishing the Draft Release on GitHub

Because `releaseDraft: true` is set in the workflow, all installer files are attached automatically to a **Draft Release** — the release is **not publicly visible** until you manually publish it.

### Steps to Publish

1. Open the **Actions** tab and wait for the **"Build and Release Desktop App"** workflow to show a green ✅ across all jobs:
   `https://github.com/irorikon/termimus-ssh/actions`

2. Open the **Releases** tab:
   `https://github.com/irorikon/termimus-ssh/releases`

3. You will see a **Draft** release titled `Termimus vX.Y.Z` with the CI installers already attached (`.deb`, `.rpm`, `.AppImage` for x64 and ARM64, `.msi`, `.exe`, their `.sig` files and `latest.json`). Add the locally built macOS files (see "macOS build (local)" above): the two `.dmg` files, the two `.app.tar.gz` files with their `.sig`, and the `darwin-aarch64` / `darwin-x86_64` entries in `latest.json`.

4. Click **Edit** (pencil icon) on the draft:
   - Fill in or adjust the release notes.
   - **Do not delete or rename the attached installer files.** `install/install.sh` and `install/install.ps1` find them by name (the macOS `.dmg` is matched by architecture; `install/install.sh` on macOS also needs the `_universal.app.tar.gz` updater bundle).

5. Click the green **Publish release** button.

> ⚠️ **Important**: Do **not** click "Draft a new release" manually when a tag build is in progress. The manually-created draft will not have the installer files from the automated build attached.

---

## 6. Release Notes Template

When editing and publishing the draft release on GitHub, use this format:

```markdown
## What's New in vX.Y.Z

### ✨ Highlights
- Feature or fix description
- Feature or fix description

### 📥 Download Installers

| Platform | File | Notes |
|---|---|---|
| Linux | `.deb` / `.rpm` / `.AppImage` | x64 and ARM64, attached below |
| macOS | `.dmg` | Apple Silicon `aarch64` and Universal (Intel + Apple Silicon) |
| Windows | `.msi` / `.exe` | Attach below |

### 🐳 Self-Hosted Sync Server (Docker)
```bash
docker run -d \
  --name termimus-sync \
  -p 8080:8080 \
  -v termimus_data:/data \
  -e TERMIMUS_AUTH_TOKEN="your-secure-token" \
  ghcr.io/termimus/termimus-sync:vX.Y.Z
```
```

---

## 7. Troubleshooting & Rollback

### If a CI Build Fails
1. Open the failing workflow run in the **Actions** tab.
2. Click the failing job to read the error log.
3. Fix the issue on `main`, then delete and recreate the tag.

### Deleting a Tag That Was Pushed by Mistake

```bash
# Delete the local tag
git tag -d vX.Y.Z

# Delete the tag on GitHub
git push origin --delete vX.Y.Z
```

After fixing the code, recreate and re-push the tag.

### Hotfix Flow (Urgent Patch After a Public Release)

```bash
# Create a hotfix branch from the release tag
git checkout -b hotfix/vX.Y.Z+1 vX.Y.Z

# Apply the fix, commit, then merge back to main
git checkout main
git merge hotfix/vX.Y.Z+1 --no-ff

# Bump PATCH version in all 4 files, then push a new tag
git tag -a vX.Y.(Z+1) -m "Termimus vX.Y.(Z+1): hotfix for <issue>"
git push origin main vX.Y.(Z+1)
```
