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

Pushing a `v*` tag starts `.github/workflows/release.yml` on `windows-latest`. The workflow checks out the tag, installs the pinned Rust, Node, and pnpm toolchains, and installs locked dependencies. It does not run the full health-check gate. Before publication it imports the base64 PFX from `WINDOWS_CERTIFICATE` using `WINDOWS_CERTIFICATE_PASSWORD`, checks that the imported certificate has a private key and that its thumbprint matches `bundle.windows.certificateThumbprint` in `src-tauri/tauri.conf.json`, and verifies that the tag version matches the configured app version.

CI then runs `scripts/publish-release.ps1 -Version <v> -Repo <owner/repo> -CiMode`, with `TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. The release job sets `CARGO_BUILD_JOBS=2` and uses a reduced Cargo release profile because the GitHub runner has 4 vCPU and 16 GB of memory. For build-only validation on a dispatched ref, run `gh workflow run release.yml --ref main -f tag=vX.Y.Z -f dry_run=true`; it builds without publishing. The publisher builds the app and payload, signs the payload, and publishes the shell, NSIS fallback, signatures, and updater manifest. The workflow then fetches the published release and verifies required asset names, the `latest.json` version and target, and minisign signature structure. Release notes are extracted from `CHANGELOG.md`. If the workflow fails, fix or rerun the tag workflow rather than publishing an unvalidated artifact set.

## Verifying a release

1. Find the workflow run for the tag with `gh run list --workflow=release.yml`; confirm the run completed successfully for the intended tag.
2. Check the release assets against the contract: `MiControl_<version>_payload.zip` and its `.sig`, `MiControl_Setup.exe` (static setup shell), `MiControl_<version>_x64-setup.exe` (NSIS fallback), and `latest.json`. The CI workflow also requires the NSIS `.sig` asset.
3. Confirm `latest.json` has the intended version and points to the signed payload, not the NSIS installer. CI checks the manifest target and minisign signature format.

`MiControl_Setup.exe` uses the project's self-signed Authenticode certificate. On other machines Windows may display an unknown publisher warning; this is the same caveat as v0.2.22. The updater payload signature is separate from Authenticode signing.

If CI publication is unavailable, the local fallback is `pwsh scripts/publish-release.ps1 -Version <v>` from the repository root in PowerShell, with the signing key and required signing material configured.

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
