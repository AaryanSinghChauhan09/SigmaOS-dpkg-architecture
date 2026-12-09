#![forbid(unsafe_code)]
//! dpkg-architecture — Debian architecture variable tool.
//!
//! Table-driven equivalent of dpkg's `dpkg-architecture`: knows the
//! full set of Debian architectures (including non-Linux ports and
//! libc variants) and expands each into the `DEB_*_ARCH_*`,
//! `DEB_*_GNU_*` and `DEB_*_MULTIARCH` variable family used by
//! debian/rules and dpkg-buildpackage.

mod table;

use std::collections::BTreeMap;

/// Per-architecture tuple captured from dpkg's arch table.
#[derive(Debug, Clone)]
pub struct ArchInfo {
    pub abi: &'static str,
    pub bits: &'static str,
    pub cpu: &'static str,
    pub endian: &'static str,
    pub libc: &'static str,
    pub os: &'static str,
    pub gnu_cpu: &'static str,
    pub gnu_system: &'static str,
    pub gnu_type: &'static str,
    pub multiarch: &'static str,
}

/// Look up a Debian architecture name; `Err` contains the name.
pub fn arch_info(name: &str) -> Result<&'static ArchInfo, String> {
    table::ARCHES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, i)| i)
        .ok_or_else(|| format!("unknown Debian architecture '{}'", name))
}

/// All known architecture names, sorted.
pub fn known_arches() -> Vec<&'static str> {
    table::ARCHES.iter().map(|(n, _)| *n).collect()
}

/// Does Debian architecture `name` match dpkg arch wildcard `pattern`?
///
/// dpkg-architecture(1) wildcard forms:
///   `any`                    — every architecture
///   `<os>-any`               — every arch on that OS (`linux-any`)
///   `any-<arch>`             — that arch on any OS
///   `<os>-<arch>`            — that arch on that OS (`linux-amd64`)
///   `<arch>`                 — exact architecture name
/// Bare `*`/`?` globbing is NOT supported (verified against real tool).
pub fn wildcard_match(pattern: &str, name: &str) -> bool {
    if pattern == "any" {
        return true;
    }
    if pattern == name {
        return true;
    }
    let info = match arch_info(name) {
        Ok(i) => i,
        Err(_) => return false,
    };
    if let Some(os) = pattern.strip_suffix("-any") {
        return info.os == os;
    }
    // `<os>-<arch>`: split at the FIRST '-' — the arch part may itself
    // contain '-' (e.g. `any-kfreebsd-amd64`, `linux-uclibc-linux-armel`).
    if let Some((os_part, arch_part)) = pattern.split_once('-') {
        if arch_info(arch_part).is_ok() {
            return name == arch_part && (os_part == "any" || os_part == info.os);
        }
    }
    false
}

/// Resolved host/target specification.
#[derive(Debug, Clone)]
pub struct ArchSpec {
    pub arch: String,
    /// GNU system type override (`-t`/`-T`); `None` = derive.
    pub gnu_type: Option<String>,
}

impl ArchSpec {
    /// Expand into the full DEB_{HOST,BUILD,TARGET}_* variable map.
    /// `prefix` is `HOST`, `BUILD` or `TARGET`.
    pub fn variables(&self, prefix: &str) -> Result<BTreeMap<String, String>, String> {
        let info = arch_info(&self.arch)?;
        let gnu_type = self.gnu_type.as_deref().unwrap_or(info.gnu_type);
        if self.gnu_type.is_some() && gnu_type != info.gnu_type {
            warn_type_mismatch(info.gnu_type, &self.arch, gnu_type);
        }
        // GNU_CPU/SYSTEM derive from the effective type when overridden:
        // split at the LAST '-' is wrong for e.g. arm-linux-gnueabihf;
        // dpkg stores cpu = first component, system = rest.
        let (gnu_cpu, gnu_system) = if self.gnu_type.is_some() {
            match gnu_type.split_once('-') {
                Some((c, s)) => (c.to_string(), s.to_string()),
                None => (gnu_type.to_string(), String::new()),
            }
        } else {
            (info.gnu_cpu.to_string(), info.gnu_system.to_string())
        };
        let mut m = BTreeMap::new();
        let p = |k: &str| format!("DEB_{}_{}", prefix, k);
        m.insert(p("ARCH"), self.arch.clone());
        m.insert(p("ARCH_ABI"), info.abi.into());
        m.insert(p("ARCH_BITS"), info.bits.into());
        m.insert(p("ARCH_CPU"), info.cpu.into());
        m.insert(p("ARCH_ENDIAN"), info.endian.into());
        m.insert(p("ARCH_LIBC"), info.libc.into());
        m.insert(p("ARCH_OS"), info.os.into());
        m.insert(p("GNU_CPU"), gnu_cpu);
        m.insert(p("GNU_SYSTEM"), gnu_system);
        m.insert(p("GNU_TYPE"), gnu_type.to_string());
        m.insert(p("MULTIARCH"), info.multiarch.into());
        Ok(m)
    }
}

/// Emit the gnu-type mismatch warning at most once per process
/// (host and target specs may share the same override).
fn warn_type_mismatch(default: &str, arch: &str, specified: &str) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        eprintln!(
            "dpkg-architecture: warning: default GNU system type {} for Debian arch {} does not match specified GNU system type {}",
            default, arch, specified
        );
    }
}

/// Find the Debian arch for a GNU system type (`-t`/`-T` without `-a`).
/// Exact `gnu_type` match first; failing that, match the cpu part
/// (before the first `-`) against each arch's `gnu_cpu` or `cpu`
/// field, first hit in dpkg table order — this is how the real tool
/// resolves e.g. `i386-linux-gnu` to Debian `i386` (whose canonical
/// GNU type is `i686-linux-gnu`).
pub fn arch_for_gnu_type(gnu_type: &str) -> Option<&'static str> {
    if let Some((n, _)) = table::ARCHES.iter().find(|(_, i)| i.gnu_type == gnu_type) {
        return Some(n);
    }
    // Fallback: split `cpu-system` and require BOTH the cpu part
    // (matched against gnu_cpu or cpu) and the system part (matched
    // against gnu_system) — this excludes libc/OS variants like
    // uclibc-linux-i386 when resolving i386-linux-gnu -> i386.
    let (cpu, system) = gnu_type.split_once('-')?;
    table::ARCHES
        .iter()
        .find(|(_, i)| (i.gnu_cpu == cpu || i.cpu == cpu) && i.gnu_system == system)
        .map(|(n, _)| *n)
}

/// Native build architecture: `dpkg --print-architecture` if present,
/// else uname -m mapping, else `amd64` fallback is NOT used — error.
pub fn native_arch() -> Result<String, String> {
    if let Ok(o) = std::process::Command::new("dpkg")
        .arg("--print-architecture")
        .output()
    {
        let a = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if o.status.success() && arch_info(&a).is_ok() {
            return Ok(a);
        }
    }
    if let Ok(o) = std::process::Command::new("uname").arg("-m").output() {
        let m = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let mapped = match m.as_str() {
            "x86_64" => "amd64",
            "i686" | "i586" | "i486" => "i386",
            "aarch64" => "arm64",
            "armv7l" => "armhf",
            "armv6l" => "armel",
            "ppc64le" => "ppc64el",
            "ppc64" => "ppc64",
            "s390x" => "s390x",
            "riscv64" => "riscv64",
            "loongarch64" => "loong64",
            other => other,
        };
        if arch_info(mapped).is_ok() {
            return Ok(mapped.to_string());
        }
    }
    Err("cannot determine native Debian architecture".into())
}
