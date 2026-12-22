# SigmaOS-dpkg-architecture Component Wiki

Resolves build, host, and target architecture names, GNU tuples, and multiarch paths

## Overview

SigmaOS-dpkg-architecture is a SigmaOS component. **Language:** rust · **Tier:** 2 · **Stability:** beta

**Provides:** `dpkg-architecture`, `sigmaos-dpkg-architecture`

**Depends on:** (none)

**License:** GPL-3.0-or-later · **Maturity:** Verified

**Test evidence:** 6 integration tests; differential harness vs real dpkg-architecture 1.22.6: 375/375 scenarios byte-identical (stdout/stderr/rc) across commands, options, env vars, -c exec semantics, and DPKG_DATADIR custom tables; tests/build-deb.sh PASS

## Engineering principles

SigmaOS components follow fleet-wide rules: single responsibility,
fail-fast errors, secure defaults, SOLID/GRASP, DRY/KISS/YAGNI,
AAA + FIRST testing, SigmaOS identity only, GPL-3.0-or-later, and
`#![forbid(unsafe_code)]` outside kernel/driver modules.

## Development & verification

Run the build/test/lint gates before committing:

```sh
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

See `AGENTS.md` and `COMPONENT.toml` for the full contract and agent rules.

## Roadmap

**Next milestone:** perl hash-order env output (inherently unmatchable); exotic table regex dialect beyond the implemented subset

## See Also

- [Home](Home.md)
- [SigmaOS connector](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet registry and hub

---

*This page summarizes registry metadata; implementation details are established from the component repository's source, CI, and release evidence.*
