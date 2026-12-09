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

- Faithful port of real `dpkg-architecture` 1.22.6 (396-line Perl script)
  plus `Dpkg::Arch`, `Dpkg::ErrorHandling`, `Dpkg::Getopt`,
  `Dpkg::BuildEnv` semantics. Runtime arch tables load from
  `$DPKG_DATADIR/{cputable,ostable,tupletable,abitable}`.
- Includes a mini regex engine for `config.guess` patterns
  (literals, `.`, `*`, `?`, `*?`, `[...]`/`[^...]` classes with ranges,
  `(...)` groups with `|` alternation); `^`/`$` are zero-width anchors.
- Replicates perl undef-warning text/line numbers (script lines
  225/231/281/311/317/318/348/385, Arch.pm 395/397/490/546/567,
  ErrorHandling.pm 193), `qx()` split-exec vs `sh -c` dispatch,
  `$!`/errno exit codes (die → errno, usageerr → 2), ANSI `DPKG_COLORS`,
  and signal-propagation exit codes for `-c`.
- Tuple lists are 0–4 element perl lists (missing fields = undef),
  `<cpu>` tupletable rows expand per cputable row first-wins;
  `get_valid_arches` iterates ostable×cputable in file order.
- `get_host_gnu_type`/`set_host_gnu_type` memoize per `$CC`;
  failed host resolution stores `''` (short-circuits the
  GNU-type-vs-CC warning at script line 318).
- Differential-verified: 315 cases byte-identical vs real
  (stdout/stderr/rc) across stock tables, crafted `DPKG_DATADIR`
  tables, color/env/`CC`/`dpkg`-failure/signal cases.
