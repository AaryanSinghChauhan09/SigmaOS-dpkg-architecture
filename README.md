# SigmaOS architecture resolver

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

## See Also

- [SigmaOS-dpkg-shlibs](https://github.com/AaryanSinghChauhan09/SigmaOS-dpkg-shlibs)
- [SigmaOS component registry](https://github.com/AaryanSinghChauhan09/SigmaOS-meta/blob/main/COMPONENTS.toml)
