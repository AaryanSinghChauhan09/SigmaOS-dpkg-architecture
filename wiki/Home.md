# SigmaOS-dpkg-architecture

Resolves build, host, and target architecture names, GNU tuples, and multiarch paths

**Status:** Implemented · stability `beta` · rust · GPL-3.0-or-later

## Component Contract

- **Provides:** `dpkg-architecture`, `sigmaos-dpkg-architecture`
- **Depends on:** none declared
- **Test evidence:** `6 integration tests; differential harness vs real dpkg-architecture 1.22.6: 375/375 scenarios byte-identical (stdout/stderr/rc) across commands, options, env vars, -c exec semantics, and DPKG_DATADIR custom tables; tests/build-deb.sh PASS`
- **Next milestone:** perl hash-order env output (inherently unmatchable); exotic table regex dialect beyond the implemented subset

## Modules

- `table`

## Overview

This component provides architecture lookup for SigmaOS build and packaging
tools. Its library resolves build, host, and target architecture names, GNU
tuples, multiarch directory names, ABI attributes, and architecture filters.
The command-line program exposes the standard `DEB_*` build variables.

Architecture tables load from `DPKG_DATADIR` when set; otherwise the component
uses the system data directory.

## Use

```sh
tools-sigmaos.sh -a arm64 -q DEB_HOST_MULTIARCH
tools-sigmaos.sh -t aarch64-linux-gnu -q DEB_HOST_ARCH
tools-sigmaos.sh -L
```

The Rust library also exposes the same table-backed mappings for other SigmaOS
components, including `arch_to_gnutriplet`, `arch_to_multiarch`,
`gnu_to_multiarch`, and `arch_is_concerned`.

## Build and verify

```sh
cargo fmt --check
cargo test
cargo clippy -- -D warnings
```

The crate forbids unsafe Rust and uses GPL-3.0-or-later.

## Packaging

`scripts/build-deb.sh` builds the binary with cargo and packs it as
`sigmaos-dpkg-architecture_<ver>_<arch>.deb` via `dpkg-deb` for the SigmaOS Debian
overlay (`SigmaOS-pkgs-deb`, suite `trixie-sigmaos`). The binary
installs as `/usr/bin/sigmaos-dpkg-architecture` — never the upstream archive name — so
it cannot collide with the corresponding Debian package.
`tests/build-deb.sh` verifies the package. Flags: `--debug`,
`--output=DIR`, `--version=VER` (default `0.1.0-1` from `Cargo.toml`).

## What's next

- Declared next milestone: perl hash-order env output (inherently unmatchable); exotic table regex dialect beyond the implemented subset
- Verify declared maturity against `cargo test` evidence in STATUS.md; close any gap before claiming a higher tier.
- Agent entry points: `AGENTS.md` (rules), `STATUS.md` (current state + fleet connections), `COMPONENT.toml` (contract), `wiki/` (full docs).

## See Also

- [SigmaOS-dpkg-shlibs](https://github.com/AaryanSinghChauhan09/SigmaOS-dpkg-shlibs) — Inspects ELF objects, resolves shared-library paths, and parses symbol metadata
- [SigmaOS component registry](https://github.com/AaryanSinghChauhan09/SigmaOS-meta/blob/main/COMPONENTS.toml)

## Links

- [Repository](https://github.com/AaryanSinghChauhan09/SigmaOS-dpkg-architecture)
- [README](../README.md) · [AGENTS](../AGENTS.md) · [COMPONENT.toml](../COMPONENT.toml)
- [SigmaOS Fleet Registry](https://github.com/AaryanSinghChauhan09/SigmaOS)
- [SigmaOS Documentation](https://github.com/AaryanSinghChauhan09/SigmaOS/wiki)
