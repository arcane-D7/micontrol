# Release process

MiControl is currently at 0.2.36. The most recently published release is v0.2.22; releases are not cut by `pnpm run release`. Version changes use `scripts/sync-version.cjs`, while the local publisher and tag-triggered CI follow the shared artifact contract in `scripts/release-contract.mjs`.

## Release artifact contract

The decoupled release contains:

- `MiControl_<version>_payload.zip` and its `.sig`: versioned application payload and minisign signature.
- `latest.json`: Tauri updater manifest pointing to that payload and signature, never to the NSIS installer.
- `MiControl_Setup.exe`: static, stable-hash setup shell, Authenticode-signed with the project's self-signed certificate.
- `MiControl_<version>_x64-setup.exe`: versioned NSIS fallback, not the updater artifact.

The shell applies the payload; updates do not replace the shell. See [installer decoupling](installer-decoupling.md) for install and update flows.

## Version and changelog

1. Add the release entry to `CHANGELOG.md` in the project's PT-PT style.
2. Synchronize version files with `node scripts/sync-version.cjs <version>` and verify `pnpm run version:check`.
3. Commit the version and changelog changes before creating the release tag.
4. Release notes are extracted from the matching changelog section by `node scripts/extract-changelog.mjs <version> <output-file>`.

Do not use the removed `pnpm run release` workflow.

## Local publication

The local publisher is `scripts/publish-release.ps1`. It builds or reuses the static shell, builds the application payload, signs the payload, creates `latest.json`, stages the NSIS fallback, and validates names and contents through the release contract. Run it from Windows PowerShell with the intended version and the required signing material configured. Inspect its final staged artifact report before publication. The local script is also the recovery path if a CI release run cannot complete.

## Tag workflow

The `release.yml` tag workflow is the CI publication path: push a version tag only after the release commit is ready; CI runs the health gate, builds and signs the release assets, validates the contract, then publishes the GitHub Release with notes extracted from `CHANGELOG.md`. Confirm the workflow run and the published asset list. If the run fails, repair or rerun that tag workflow rather than publishing an unvalidated artifact set.

## Signing

- **Updater payload:** minisign-compatible signing key configured for Tauri updater verification. CI uses `TAURI_SIGNING_PRIVATE_KEY` and, when set, `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. The public key is embedded in `src-tauri/tauri.conf.json`. `latest.json` carries the payload signature.
- **Windows executables:** Authenticode signing uses the project's self-signed certificate. Windows may show an untrusted publisher warning until a trusted CA certificate is adopted. This is separate from updater signature verification.
- Always set the intended updater private key explicitly. Do not rely on key auto-discovery.

## Health gate

Run the same project health script used by CI. On a constrained Windows host, cap Rust parallel jobs:

```bash
CI=true pnpm install --frozen-lockfile
CARGO_BUILD_JOBS=4 node scripts/health-check.mjs
```

Do not pipe the gate through a filter because the filter can mask its exit status. Capture and check the command's actual exit code. The gate covers synchronized versions, Rust formatting/lints/tests, frontend type/lint/format/tests/build, i18n and static safety checks. Its printed step list is authoritative when the check count changes.

## Contract validation

For an already staged asset directory, validate the canonical names and manifest target with:

```bash
node scripts/release-contract.mjs names <version>
node scripts/release-contract.mjs check <version> <staged-assets-directory>
```

The release is not verified until the workflow or local publisher reports success and the published assets and `latest.json` match the contract.
