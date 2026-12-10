# AGENTS.md — SigmaOS-dpkg-architecture

## Build & Test

```sh
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

## Rules

- No unsafe code (`#![forbid(unsafe_code)]`).
- No hardcoded secrets — env vars or secret manager only.
- GPL-3.0-or-later. SigmaOS identity only; no upstream project references.
- Single `main` branch; feature branches only for work needing tests.
- Tests follow AAA pattern.
- Component manifest: `COMPONENT.toml`. Interconnect: `tools-sigmaos.sh`.
- NO DEMO & NO STUB — real working code only.

## Component notes

- Architecture tables load from `$DPKG_DATADIR` when configured and are
  otherwise read from the system data directory.
- The table parser preserves row order and supports tuple expansion, wildcard
  matching, and the regular-expression subset used by architecture data.
- The CLI computes build, host, and target variable families, formats
  diagnostics, and propagates child-process exit and signal results.
- Public library helpers provide GNU triplet, multiarch, ABI-attribute, and
  architecture-filter lookups for sibling components.
- Keep the implementation table-driven; do not duplicate architecture
  mappings in consumer repositories.
