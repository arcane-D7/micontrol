# Documentation index

## Living documentation

- [README](../README.md): product overview, installation, development, and checks.
- [Architecture](architecture.md): current frontend, Rust modules, services, and data paths.
- [Release process](release.md): release contract, signing, health gate, and publication.
- [Installer decoupling](installer-decoupling.md): static shell and versioned payload design.
- [Crash reporting and recovery](crash-reporting.md): local panic records, WER dumps, and watchdog behavior.
- [Logging](LOGGING.md): log locations, rotation, lifecycle markers, and diagnostics.
- [Frontend architecture](frontend-architecture.md), [hardware feature guide](adding-a-hardware-feature.md), and [AI features](ai-features.md).
- [Privacy policy versioning](privacy-policy-versioning.md), [branch protection](branch-protection.md), and [brand guide](brand/BRAND.md).

## Historical and investigative material

- [`audit/`](audit/): audit reports, C4 reviews, dated investigation rounds, and memory-leak evidence. These are point-in-time records, not current product specifications.
- [`reverse-engineering/`](reverse-engineering/): hardware, driver, WMI, EC, and protocol findings.
- [`notes/`](notes/): focused findings and validation notes retained for context.
- [`deprecated/`](deprecated/): superseded plans and release snapshots.
- [`code-review/`](code-review/): dated review reports.

Other dated reports at the top level of `docs/` are historical snapshots unless explicitly identified as living documentation above. Check the source and date before relying on them.
