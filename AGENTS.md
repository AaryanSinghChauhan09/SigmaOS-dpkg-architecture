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
- Faithful port of upstream dpkg-architecture 1.22.6 (perl script +
  Dpkg::Arch): all commands (-l/-L/-e/-i/-q/-s/-u/-c), host/target/build
  coherency checks, Getopt-style normalize_options, perl `die`/`warning`
  diagnostics with uninit-value line numbers, DPKG_DATADIR table loading
  (cputable/ostable/abitable/tupletable incl. <cpu> expansion), and
  CC -dumpmachine host detection.
- `-c` exec replicates perl semantics: single-scalar shell-metachar
  test (empirically verified set) -> `sh -c`, else perl `split ' '`
  whitespace split + execvp; tied-%ENV stores undef as empty string.
- Differential-verified: 375/375 scenarios byte-identical vs real
  dpkg-architecture (only env-order output differs — perl hash
  randomization, unmatchable even real-vs-real).
- Public library helpers provide GNU triplet, multiarch, ABI-attribute, and
  architecture-filter lookups for sibling components.
- Keep the implementation table-driven; do not duplicate architecture
  mappings in consumer repositories.

## Repository Skill

- Read `.agents/skills/sigmaos-dpkg-architecture-maintenance/SKILL.md` before changing code, tests, manifests, or documentation.
- Also load `~/.agents/skills/sigmaos-universal-component-maintenance/SKILL.md` (universal rules for all SigmaOS repos).
- Also load `~/.agents/skills/sigmaos-engineering-principles-extended/SKILL.md` (domain-specific rules).
- Also load `.agents/skills/sigmaos-debian-mint-parity/SKILL.md`, `.agents/skills/sigmaos-testing-and-verification/SKILL.md`, and `.agents/skills/sigmaos-docs-wiki-and-security/SKILL.md`.
