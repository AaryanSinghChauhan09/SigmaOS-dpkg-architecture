#![forbid(unsafe_code)]
//! dpkg-architecture — Debian architecture variables.

use sigmaos_dpkg_architecture::{
    arch_for_gnu_type, arch_info, known_arches, native_arch, wildcard_match, ArchSpec,
};
use std::collections::BTreeMap;
use std::process::ExitCode;

fn usage() -> ! {
    eprintln!("usage: dpkg-architecture [options] [command]");
    eprintln!("  -l, --list                 list variables (default)");
    eprintln!("  -L, --list-known           list known architectures");
    eprintln!("  -e, --equal <arch>         print arch & exit 0 if it equals host");
    eprintln!("  -i, --is <wildcard>        exit 0 if host arch matches wildcard");
    eprintln!("  -q, --query <variable>     print value of one variable");
    eprintln!("  -s, --print-set            print shell assignments");
    eprintln!("  -u, --print-unset          print shell unset commands");
    eprintln!("  -a, --host-arch <arch>     set host Debian architecture");
    eprintln!("  -t, --host-type <type>     set host GNU system type");
    eprintln!("  -A, --target-arch <arch>   set target Debian architecture");
    eprintln!("  -T, --target-type <type>   set target GNU system type");
    eprintln!("  -W, --match-wildcard <w>   filter -L by wildcard");
    eprintln!("  -B, --match-bits <bits>    filter -L by bits");
    eprintln!("  -E, --match-endian <e>     filter -L by endianness");
    eprintln!("      --print-format <f>     shell|make for -s/-u");
    std::process::exit(2);
}

struct Opts {
    host_arch: Option<String>,
    host_type: Option<String>,
    target_arch: Option<String>,
    target_type: Option<String>,
    match_wildcard: Option<String>,
    match_bits: Option<String>,
    match_endian: Option<String>,
    print_format: String,
    cmd: Cmd,
    query: Option<String>,
    equal: Option<String>,
    is: Option<String>,
}

enum Cmd {
    List,
    ListKnown,
    PrintSet,
    PrintUnset,
}

fn take(args: &mut impl Iterator<Item = String>, flag: &str) -> String {
    args.next().unwrap_or_else(|| {
        eprintln!("dpkg-architecture: option '{}' requires an argument", flag);
        usage()
    })
}

fn parse() -> Result<Opts, String> {
    let mut o = Opts {
        host_arch: None,
        host_type: None,
        target_arch: None,
        target_type: None,
        match_wildcard: None,
        match_bits: None,
        match_endian: None,
        print_format: "shell".into(),
        cmd: Cmd::List,
        query: None,
        equal: None,
        is: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-l" | "--list" => o.cmd = Cmd::List,
            "-L" | "--list-known" => o.cmd = Cmd::ListKnown,
            "-s" | "--print-set" => o.cmd = Cmd::PrintSet,
            "-u" | "--print-unset" => o.cmd = Cmd::PrintUnset,
            "-q" | "--query" => o.query = Some(take(&mut args, "-q")),
            "-e" | "--equal" => o.equal = Some(take(&mut args, "-e")),
            "-i" | "--is" => o.is = Some(take(&mut args, "-i")),
            "-a" | "--host-arch" => o.host_arch = Some(take(&mut args, "-a")),
            "-t" | "--host-type" => o.host_type = Some(take(&mut args, "-t")),
            "-A" | "--target-arch" => o.target_arch = Some(take(&mut args, "-A")),
            "-T" | "--target-type" => o.target_type = Some(take(&mut args, "-T")),
            "-W" | "--match-wildcard" => o.match_wildcard = Some(take(&mut args, "-W")),
            "-B" | "--match-bits" => o.match_bits = Some(take(&mut args, "-B")),
            "-E" | "--match-endian" => o.match_endian = Some(take(&mut args, "-E")),
            "--print-format" => {
                let f = take(&mut args, "--print-format");
                if f != "shell" && f != "make" {
                    return Err(format!("invalid --print-format '{}'", f));
                }
                o.print_format = f;
            }
            "-h" | "--help" | "-?" => usage(),
            "--version" => {
                println!("dpkg-architecture (SigmaOS) 0.1.0");
                std::process::exit(0);
            }
            s if s.starts_with('-') => return Err(format!("unknown option '{}'", s)),
            s => return Err(format!("unexpected argument '{}'", s)),
        }
    }
    Ok(o)
}

fn spec_from(
    arch: Option<String>,
    gnu_type: Option<String>,
    native: &str,
) -> Result<ArchSpec, String> {
    match (arch, gnu_type) {
        (Some(a), t) => {
            arch_info(&a)?;
            Ok(ArchSpec {
                arch: a,
                gnu_type: t,
            })
        }
        (None, Some(t)) => {
            let a = arch_for_gnu_type(&t)
                .ok_or_else(|| format!("cannot determine architecture for GNU type '{}'", t))?;
            Ok(ArchSpec {
                arch: a.to_string(),
                gnu_type: Some(t),
            })
        }
        (None, None) => Ok(ArchSpec {
            arch: native.to_string(),
            gnu_type: None,
        }),
    }
}

fn all_vars(o: &Opts) -> Result<BTreeMap<String, String>, String> {
    let native = native_arch()?;
    let mut m = BTreeMap::new();
    let host = spec_from(o.host_arch.clone(), o.host_type.clone(), &native)?;
    for (k, v) in host.variables("HOST")? {
        m.insert(k, v);
    }
    // Build arch = native unless overridden via env (unsupported here).
    let build = ArchSpec {
        arch: native.clone(),
        gnu_type: None,
    };
    for (k, v) in build.variables("BUILD")? {
        m.insert(k, v);
    }
    // Target defaults to the host spec when -A/-T are not given.
    let target = match (&o.target_arch, &o.target_type) {
        (None, None) => host.clone(),
        (ta, tt) => spec_from(ta.clone(), tt.clone(), &native)?,
    };
    for (k, v) in target.variables("TARGET")? {
        m.insert(k, v);
    }
    Ok(m)
}

fn main() -> ExitCode {
    let o = match parse() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("dpkg-architecture: error: {}", e);
            usage()
        }
    };

    // -L does not need host resolution.
    if matches!(o.cmd, Cmd::ListKnown) {
        for a in known_arches() {
            let (w, b, e) = (&o.match_wildcard, &o.match_bits, &o.match_endian);
            let info = arch_info(a).unwrap();
            let ok = w.as_deref().is_none_or(|w| wildcard_match(w, a))
                && b.as_deref().is_none_or(|b| info.bits == b)
                && e.as_deref().is_none_or(|e| info.endian == e);
            if ok {
                println!("{}", a);
            }
        }
        return ExitCode::SUCCESS;
    }

    let vars = match all_vars(&o) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("dpkg-architecture: error: {}", e);
            return ExitCode::from(25);
        }
    };

    if let Some(q) = &o.query {
        match vars.get(q) {
            Some(v) => println!("{}", v),
            None => {
                eprintln!("dpkg-architecture: error: unknown variable '{}'", q);
                return ExitCode::FAILURE;
            }
        }
        return ExitCode::SUCCESS;
    }

    if let Some(e) = &o.equal {
        return if vars.get("DEB_HOST_ARCH").map(String::as_str) == Some(e.as_str()) {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }

    if let Some(pat) = &o.is {
        let host = vars.get("DEB_HOST_ARCH").cloned().unwrap_or_default();
        return if wildcard_match(pat, &host) {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        };
    }

    match o.cmd {
        Cmd::List => {
            for (k, v) in &vars {
                println!("{}={}", k, v);
            }
        }
        Cmd::PrintSet => {
            if o.print_format == "make" {
                for (k, v) in &vars {
                    println!("export {} = {}", k, v);
                }
            } else {
                let assigns: Vec<String> = vars
                    .iter()
                    .map(|(k, v)| format!("{}={}", k, v.replace('\'', "'\\''")))
                    .collect();
                println!(
                    "{}; export {}",
                    assigns.join("; "),
                    vars.keys().cloned().collect::<Vec<_>>().join(" ")
                );
            }
        }
        Cmd::PrintUnset => {
            if o.print_format == "make" {
                for k in vars.keys() {
                    println!("undefine {}", k);
                }
            } else {
                println!(
                    "unset {}",
                    vars.keys().cloned().collect::<Vec<_>>().join(" ")
                );
            }
        }
        Cmd::ListKnown => unreachable!(),
    }
    ExitCode::SUCCESS
}
