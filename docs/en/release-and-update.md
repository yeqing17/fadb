[中文](../release-and-update.md) | English

# Dual-host releases and in-app updates

This document describes how Fadb publishes the same Windows artifacts from one version number to GitHub and Gitee, and how an installed desktop build discovers, downloads, verifies, and replaces itself.

Relevant files:

- [Release workflow](../../.github/workflows/release.yml)
- [Gitee release synchronization script](../../.github/scripts/sync_gitee_release.py)
- [Desktop update implementation](../../apps/fadb-desktop/src/runtime/update.rs)
- [Desktop update state, UI actions, and replacement logic](../../apps/fadb-desktop/src/app/update.rs)
- [Update-check result types](../../crates/fadb-domain/src/lib.rs)

## 1. Overview

```text
Developer: bump versions -> commit -> tag vX.Y.Z -> push to GitHub
                                            |
                                            v
GitHub Actions: Release
  validate -> build (Windows) -> one artifact set (exe + zip + SHA256 manifest)
                                      |                           |
                                      v                           v
                              GitHub Release            when GITEE_TOKEN exists
                              API / gh release          sync_gitee_release.py
                                                                  |
                                                                  v
                                                        Gitee Release + assets
                                                                  ^
                                                                  |
                          (source commits and tag must be pushed to Gitee first)

Installed Fadb:
  query GitHub and Gitee releases/latest concurrently
    -> compare semantic versions -> choose primary host and same-version mirrors
    -> stream into the executable directory while hashing with SHA256
    -> fetch checksum manifest -> compare -> rename to .new
    -> user clicks Restart -> old exe becomes .old -> new exe takes its name -> launch it
```

Key properties:

- **Build once.** Gitee does not compile again; it receives the same files produced by GitHub Actions.
- **One version source.** The running version reported by the desktop app is the Cargo package version embedded at compile time.
- **Verified downloads.** The standalone `.exe` is the only in-app update asset. A release without its checksum manifest degrades to a release-page link.
- **Download fallback.** When both hosts publish a verifiable binary for the same version, Gitee is tried first and GitHub is the fallback.
- **Source synchronization is separate.** The workflow publishes Releases and assets; it does not push git commits or tags to Gitee.

## 2. Release workflow

The workflow lives in [release.yml](../../.github/workflows/release.yml). It runs on:

1. A pushed `v*` tag.
2. A manual `Release` run with an existing tag, for example `v0.8.23`. `inputs.tag` takes precedence over `github.ref_name`.

### 2.1 validate: version and quality gates

- The tag must be a `v`-prefixed SemVer tag (prerelease/build suffixes are allowed).
- Without the leading `v`, it must exactly equal the `fadb` package version reported by `cargo metadata --no-deps --locked`.
- The Cargo `repository` must still be `https://github.com/yeqing17/fadb`.
- A version containing `-` is treated as a prerelease; `prerelease=true` is passed to publishing jobs.
- `cargo fmt --all --check` and strict Clippy run here.

The tag is therefore not arbitrary and must match the Cargo version, or the workflow stops before building.

### 2.2 build: one artifact set

The Windows job uses Rust 1.90.0 and:

1. Runs `cargo test --workspace --locked`.
2. Builds release `fadb.exe` for `x86_64-pc-windows-msvc`.
3. Produces three assets (example tag `v0.8.24`):

   | File | Purpose |
   | --- | --- |
   | `fadb-v0.8.24-x86_64-pc-windows-msvc.exe` | Bare executable downloaded by the in-app updater |
   | `fadb-v0.8.24-x86_64-pc-windows-msvc.zip` | Manual installation bundle with `fadb.exe`, `README.md`, both licenses, and `NOTICE` |
   | `fadb-v0.8.24-SHA256SUMS.txt` | SHA256 of the zip and exe, one `<hash>  <filename>` per line |

4. Opens the zip and checks its exact entry set.
5. Uploads the Actions artifact `fadb-release-windows-x86_64`, retained for 7 days.

Self-update deliberately uses the bare exe so the client never parses a zip. The zip is for first-time or offline installation.

### 2.3 release: publish to GitHub

The `release` job downloads the built artifact and uses the workflow's `GITHUB_TOKEN`:

- Existing release: `gh release upload --clobber` replaces the three assets.
- Missing release: `gh release create --verify-tag` creates it with generated notes; prereleases add `--prerelease`.

Failures in `validate`, `build`, or `release` are reflected in the workflow result.

### 2.4 publish-gitee: upload the same assets to Gitee

This job runs in parallel with GitHub's `release` job. Both need `validate` and `build` and download the **same Actions artifact**.

It checks `secrets.GITEE_TOKEN` first:

- Empty: emits a warning, sets `enabled=false`, and skips the upload step. GitHub publishing is unaffected. The job itself can still look green; the step log reveals the skip.
- Present: passes the token only through the `GITEE_TOKEN` environment variable to [sync_gitee_release.py](../../.github/scripts/sync_gitee_release.py), which uploads the assets to the Gitee release.

Current hard-coded/default repository settings:

| Item | Value |
| --- | --- |
| Gitee owner / repo | `yeqing_17` / `fadb` |
| GitHub owner / repo | `yeqing17` / `fadb` |
| Gitee `target_commitish` | `master` |
| Asset directory | `dist/` |
| Release notes source | Current-version entry in `CHANGELOG.md` |

Gitee Go is not involved. GitHub Actions builds the binaries; Gitee only receives release metadata and assets through its API.

> In the release runs up to v0.8.23, the repository did not supply `GITEE_TOKEN` to Actions and the upload step was skipped. The Gitee assets for v0.8.22 and v0.8.23 were uploaded by running the same script locally with the token supplied through the process environment. Once the repository secret is configured, later tag pushes can synchronize automatically.

## 3. How Gitee attachments are uploaded

The script is `.github/scripts/sync_gitee_release.py` and uses only the Python 3 standard library. It calls Gitee API v5 (default `https://gitee.com/api/v5`) with `Authorization: token <GITEE_TOKEN>`.

### 3.1 Local preflight

Before touching Gitee it:

1. Derives the three exact filenames from the tag and requires the exe and zip to exist and be non-empty.
2. Parses the checksum manifest: 64 hex digits plus filename per line.
3. Recomputes SHA256 of exe and zip in 1 MiB chunks and compares them to the manifest; mismatch fails immediately.
4. Extracts the `## [x.y.z]` section from `CHANGELOG.md` as release notes; missing or empty notes fail.
5. Appends links to the GitHub and Gitee releases.

`--dry-run` still performs local verification and lookup, but only prints what would be created, replaced, or uploaded.

### 3.2 Find or create the Gitee release

- First `GET /repos/{owner}/{repo}/releases/tags/{tag}`.
- On 404, `POST /repos/{owner}/{repo}/releases` with `tag_name`, `name`, `body`, `target_commitish`, and `prerelease`. The commitish comes from `--target-commitish` (CI passes `master`); prereleases set `prerelease=true`.
- An existing release for the tag is reused. **Its existing title, body, and target commit are not updated.** Correct those on Gitee first if needed.

Release creation POSTs are not retried, avoiding duplicates when a response is lost. A rerun looks the tag up again.

### 3.3 Replace attachments and upload

1. Page through existing attachments (100 per page until a short page).
2. Delete only old attachments whose names equal one of the three desired assets via `DELETE /releases/{release_id}/attach_files/{attachment_id}`. Other attachments stay.
3. Upload exe, zip, then checksum manifest with `POST /releases/{release_id}/attach_files`. The script constructs its own `multipart/form-data` body, field `file`, content type `application/octet-stream`.
4. Upload timeout is 600 seconds; POST uploads are not retried. A failed run is rerun, which removes same-named assets first.

**The checksum manifest is deliberately uploaded last.** A partial failure should leave a release without a manifest, not a downloadable binary that looks verifiable. Without a manifest the client does not offer an in-app download.

The script reads each attachment into memory for the multipart body, which is fine for the current roughly 16 MiB executable. Significantly larger binaries would warrant streaming uploads.

### 3.4 Server-side read-back

After upload it lists attachments again and checks that all three names exist and Gitee's reported size equals the local size for each.

This read-back verifies **presence and size**. Hashes were checked locally; this script does not download the Gitee copy and recompute it. The desktop client independently verifies SHA256 after downloading.

Ordinary GET/JSON calls retry up to three times on 429, 500, 502, 503, 504, or network failures with exponential backoff. POSTs are not retried.

### 3.5 Running the sync manually

If Actions has no Secret, run the same script after obtaining the three artifacts and placing them in `dist/`:

```bash
GITEE_TOKEN='provided through this process environment only' python3 .github/scripts/sync_gitee_release.py \
  --tag v0.8.24 \
  --assets-dir dist \
  --changelog CHANGELOG.md \
  --target-commitish master
```

Options: `--owner`, `--repo`, `--github-owner`, `--prerelease`, `--dry-run`, `--api-base`. Never store the token in shell history, scripts, the repository, or logs.

## 4. Version synchronization

"The same version on both hosts" covers five related pieces that do not all update each other automatically:

1. **Compiled version:** `workspace.package.version` in the root [Cargo.toml](../../Cargo.toml); version declarations for internal path dependencies and workspace package versions in `Cargo.lock` must move with it. The desktop app embeds it via `env!("CARGO_PKG_VERSION")`.
2. **Changelog:** [CHANGELOG.md](../../CHANGELOG.md) needs a matching `## [x.y.z] - date` section. Gitee release notes come directly from it.
3. **GitHub tag:** pushing `vX.Y.Z` triggers Release. The tag version must match Cargo's `fadb` package version.
4. **Gitee source and tag:** push these separately to Gitee. The workflow's sync script does not push git branches or tags. Do this before creating the Gitee release; otherwise `target_commitish=master` may resolve to stale Gitee source.
5. **Both Releases and assets:** GitHub is automatable in the workflow. Gitee needs the Secret or a manual run of the script. The client queries both `/releases/latest` endpoints and considers only published, non-prerelease releases.

Recommended order:

```text
1. Update all Cargo versions, Cargo.lock, and CHANGELOG; commit and test.
2. Create an annotated tag vX.Y.Z.
3. Push master and vX.Y.Z to GitHub.
4. Push master and vX.Y.Z to Gitee.
5. Release workflow builds and publishes GitHub; with GITEE_TOKEN it uploads the same artifacts to Gitee.
6. If that job skipped, download the run's artifacts into dist/ and run the sync script for Gitee.
7. Verify both latest endpoints, the commit behind each tag, and asset sizes.
```

Pitfalls:

- **Always increment the compiled version.** The client only offers an update when the remote version is strictly greater than the running compiled version. Repacking the same version is not an upgrade.
- **Gitee does not automatically follow a GitHub tag push.** Confirm its tag points at the release commit first.
- **Fixing the Gitee tag after creating its Release is not enough.** On an existing Release the script does not reset `target_commitish`; correct the tag/release association on Gitee first and check both its page and API.
- **A Gitee skip/failure does not mean GitHub failed.** They are parallel jobs; inspect `release` and `publish-gitee` separately.

## 5. How the desktop client checks for updates

The implementation is in [update.rs](../../apps/fadb-desktop/src/runtime/update.rs) (`check_for_update` and the release evaluation/selection helpers); UI states, update event handling, and replacement/restart actions are in [app/update.rs](../../apps/fadb-desktop/src/app/update.rs).

### 5.1 Triggers

- The settings-page "Check for updates" action is manual.
- With automatic checks enabled, one is attempted about 5 seconds after launch, but only if 24 hours have passed since the last **successful** check.
- Only a successful check updates the persisted timestamp. Failures retry on the next launch.
- While downloading or holding a staged update, the check button is disabled so a new result cannot clobber that state.

### 5.2 Concurrent host queries

Current fixed APIs:

| Host | Latest stable release endpoint |
| --- | --- |
| GitHub | `https://api.github.com/repos/yeqing17/fadb/releases/latest` |
| Gitee | `https://gitee.com/api/v5/repos/yeqing_17/fadb/releases/latest` |

`tokio::join!` queries both concurrently with a 10-second total timeout and `User-Agent: fadb/<current version>`. reqwest honors system/environment proxy settings.

- One host failing logs a warning and continues with the other result.
- Both failing shows a check error with both details.
- Both succeeding without a newer version reports up to date.

Both `/releases/latest` endpoints exclude drafts and prereleases, so stable clients are not offered prerelease builds.

### 5.3 Version and asset rules

Each source goes through `evaluate_release`:

1. Strip an optional `v`/`V` from the tag, parse as SemVer, and parse the running version too. An unparsable source is ignored.
2. Only `latest > running` yields a candidate; equal or older means no update from that source.
3. Select the bare asset whose name ends in `x86_64-pc-windows-msvc.exe`, plus the manifest ending in `SHA256SUMS.txt`. The binary match is enabled only for x64 Windows builds.
4. **Both** the binary and manifest must exist to populate `asset_url` and `checksum_url`; otherwise both stay empty and only the release page link is offered.
5. Gitee omits GitHub's `html_url` and asset sizes. The release-page URL is constructed from repo and tag; size stays unknown and download progress uses HTTP `Content-Length`.

### 5.4 Choosing primary and fallback

Valid candidates sort by:

1. **Highest version**, regardless of host. A newer GitHub release wins when Gitee is stale, and vice versa.
2. For equal versions, a host with a verifiable in-app binary beats a release with only a page link.
3. On an exact tie, **Gitee wins** as the domestic primary.

Only candidates with the **same version as the winner** and both a binary and checksum become `mirrors`. An older release is never a fallback; a same-version host without verifiable assets is not a download mirror.

Examples:

| GitHub | Gitee | Primary and fallback |
| --- | --- | --- |
| v0.9.0, complete assets | v0.9.0, complete assets | Gitee primary, GitHub mirror |
| v0.9.1, complete assets | v0.9.0, complete assets | GitHub primary; Gitee is older and not a mirror |
| v0.9.0, page link only | v0.9.0, complete assets | Gitee primary |
| v0.9.0, complete assets | v0.9.0, page link only | GitHub primary |
| v0.9.1, page link only | v0.9.0, complete assets | v0.9.1 page link only; does not downgrade to v0.9.0 for download |
| request failed | v0.9.0, complete assets | Gitee primary |

## 6. Download, verification, and replacement

### 6.1 Download and fallback

Clicking Download causes `update_download_locations` to order the primary first and same-version mirrors after it.

- GET the bare exe from each source in order. Connect and read-idle timeouts are 10 seconds each; there is **no total-duration timeout**. A slow but progressing large download may continue, and the user can cancel.
- Any non-cancel failure on a source (HTTP, network, filesystem, missing/mismatched manifest, etc.) removes the partial file, logs the failure, resets progress, and tries the next same-version mirror from byte zero with a new hash.
- Cancellation stops immediately and never tries another mirror.
- Progress events are throttled to about 100 ms. Total size prefers the download response's `Content-Length`, otherwise GitHub's API asset size, otherwise the progress bar is indeterminate.

### 6.2 Files and checksum

Scratch paths sit beside the running executable:

- `<exe>.download` while streaming, e.g. `fadb.exe.download`.
- `<exe>.new` after successful verification, e.g. `fadb.exe.new`.

The client updates a SHA256 hasher as chunks are written. Only after the body ends does it fetch the checksum manifest, so one long download does not also hold a second connection. It looks up the 64-hex-digit digest by the downloaded asset's filename, case-insensitively, and compares:

- Match: rename `.download` to `.new`; UI offers Restart.
- Missing/malformed digest or mismatch: that source fails, `.download` is deleted, and the next mirror is tried or the download fails.
- Cancel/failure at any point: `.download` is removed; a partial binary is never installable.

The artifacts originate from the same Actions build, but the client still verifies every download, including fallback hosts, against the corresponding manifest.

### 6.3 Restart swap

`apply_pending_update`:

1. Locate the current exe and `.new`; error if the staged file disappeared.
2. Remove a leftover `fadb.exe.old`; rename the running exe to `.old`.
3. Rename `.new` to the real exe name. On failure, restore `.old` and report why.
4. Launch the new exe. If launch succeeds, exit the old process. If launch fails, move the new file back to `.new` and restore the old exe, leaving the staged update for another attempt.

Windows lets a running executable be renamed but not overwritten, hence `.old -> new file -> launch new process -> exit old`. The new version's `main` deletes the previous `.old`.

Notes:

- Updates replace the full exe; they are not deltas and are not downloaded or installed automatically in the background.
- The installation directory must be writable by the user, otherwise streaming/staging/rename fails with a UI/log error.
- The SHA256 manifest provides download integrity and consistency for one release, fetched over the same set of HTTPS channels. It is not an independent code-signing trust chain.
- Automatic rollback covers download/checksum errors and immediate post-replacement launch failure. If the new binary starts but misbehaves later, there is no automatic rollback to the retained `.old`.

## 7. Repository configuration and maintenance

- Configure `GITEE_TOKEN` as an Actions Secret in the GitHub repository. It needs permission to read/write releases and attachments for that repo. Keep it only in an Actions Secret or a temporary process environment variable.
- The Gitee owner/repo, target branch, and validate's GitHub `repository` check are currently constants for `yeqing17/fadb` and `yeqing_17/fadb`. Update them for a permanent fork or repository migration.
- Ordinary pushes to `master` and pull requests run [ci.yml](../../.github/workflows/ci.yml) (format, Clippy, tests, release build), not releases. Only `v*` tags or a manual Release run publish.
- Gitee mirrors artifacts built on GitHub; it is not a second independent build. Fix version/source problems at the source and tag, then re-upload the assets.
- If a Gitee upload partially fails, rerun the script. It reuses the release, deletes same-named old attachments, and re-uploads all three with the manifest last.

## 8. Test coverage and release record

The updater unit tests in `runtime/update.rs` use constructed GitHub/Gitee JSON and no network. They cover:

- Newer releases with or without a `v` prefix; equal, older, or unparsable tags stay quiet.
- Same-version tie prefers Gitee and keeps GitHub as a mirror; a higher version wins even from the nonpreferred host.
- Gitee alone is enough when GitHub fails.
- At the same version, the host offering a verifiable download wins; no matching binary produces a link-only release; Gitee's missing page fields/sizes are handled and a verifiable binary is still required.
- Assets are picked by suffix and checksums by filename, case-insensitively.

For v0.8.22/v0.8.23, the publish path was exercised: GitHub Actions validate, Windows build, and GitHub Release succeeded; the script's local checksum validation, Gitee release creation, all three uploads, and server-side size read-back succeeded; both hosts' latest endpoints returned the expected tags and assets. v0.8.23 only bumps the version from v0.8.22 so an installed v0.8.22 can exercise "discover -> download/verify -> restart/replace" in-app. That last step requires manual end-to-end verification and is not implied by unit tests or a green Release run.
