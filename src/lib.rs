#![forbid(unsafe_code)]
//! dpkg-architecture — Debian architecture variable tool.
//!
//! Faithful port of the reference Perl implementation
//! (`dpkg-architecture` + `Dpkg::Arch` + `Dpkg::ErrorHandling`):
//! the cputable/ostable/tupletable/abitable data files are loaded at
//! run time from `$DPKG_DATADIR` (default `/usr/share/dpkg`), arch
//! tuples are resolved with the same first-match regex semantics,
//! and the DEB_{BUILD,HOST,TARGET}_* variable family is computed with
//! the same env-var/`-f` precedence, diagnostics, and exit codes.

use std::collections::HashMap;
use std::io::Write;
use std::sync::{Mutex, OnceLock};

// ---------------------------------------------------------------------
// diagnostics — Dpkg::ErrorHandling report()/warn/die formats
// ---------------------------------------------------------------------

/// `$Dpkg::PROGNAME` = basename($0).
fn progname(argv0: &str) -> String {
    argv0.rsplit('/').next().unwrap_or(argv0).to_string()
}

/// perl warnings inside the script cite the script path ($0).  For a
/// shebang-invoked script that is the resolved interpreter argument;
/// emulate by resolving a bare argv0 through PATH.
fn script_path(argv0: &str) -> String {
    if argv0.contains('/') {
        return argv0.to_string();
    }
    if let Ok(paths) = std::env::var("PATH") {
        for d in paths.split(':') {
            let p = format!("{d}/{argv0}");
            if std::path::Path::new(&p).exists() {
                return p;
            }
        }
    }
    argv0.to_string()
}

/// perl's `$!` — the errno left by the last failed operation.  die
/// exits with its numeric value (255 when unset/0).
static LAST_ERRNO: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

fn note_errno(v: i32) {
    LAST_ERRNO.store(v, std::sync::atomic::Ordering::Relaxed);
}

fn die_rc() -> i32 {
    let e = LAST_ERRNO.load(std::sync::atomic::Ordering::Relaxed);
    if e != 0 {
        e
    } else {
        255
    }
}

/// Dpkg::ErrorHandling setup_color — runs once at the first report()
/// call.  In 'auto' mode it probes `-t *STDOUT or -t *STDERR`; a
/// failed probe leaves ENOTTY(25) in $!.  'always'/'never' skip it.
fn ensure_report_mode() {
    static INIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if INIT.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mode = std::env::var("DPKG_COLORS").unwrap_or_else(|_| "auto".into());
    if mode == "auto" {
        use std::io::IsTerminal;
        if !std::io::stdout().is_terminal() {
            note_errno(25); // ENOTTY
        }
    }
}

/// report() prefix: "progname: type: msg" with optional ANSI color.
fn report_line(prog: &str, kind: &str, color: &str, msg: &str) -> String {
    let color_on = match std::env::var("DPKG_COLORS")
        .unwrap_or_else(|_| "auto".into())
        .as_str()
    {
        "always" => true,
        "auto" => {
            use std::io::IsTerminal;
            std::io::stdout().is_terminal() || std::io::stderr().is_terminal()
        }
        _ => false,
    };
    if color_on {
        format!("\x1b[1m{prog}: \x1b[0m\x1b[{color}m{kind}\x1b[0m: {msg}")
    } else {
        format!("{prog}: {kind}: {msg}")
    }
}

fn error(prog: &str, msg: &str) -> ! {
    ensure_report_mode();
    let _ = writeln!(
        std::io::stderr(),
        "{}",
        report_line(prog, "error", "1;31", msg)
    );
    std::process::exit(die_rc());
}

fn syserr(prog: &str, msg: &str, err: &str) -> ! {
    error(prog, &format!("{msg}: {err}"));
}

fn warning(prog: &str, msg: &str) {
    ensure_report_mode();
    let _ = writeln!(
        std::io::stderr(),
        "{}",
        report_line(prog, "warning", "1;33", msg)
    );
}

fn usageerr(prog: &str, msg: &str) -> ! {
    ensure_report_mode();
    let _ = writeln!(
        std::io::stderr(),
        "{}",
        report_line(prog, "error", "1;31", msg)
    );
    let _ = writeln!(std::io::stderr());
    let _ = writeln!(
        std::io::stderr(),
        "Use --help for program usage information."
    );
    std::process::exit(2);
}

/// `Use of uninitialized value $VAR in <op> at <file> line <N>.`
fn uninit(file: &str, var: &str, op: &str, line: u32) {
    let _ = writeln!(
        std::io::stderr(),
        "Use of uninitialized value ${var} in {op} at {file} line {line}."
    );
}

const ARCH_PM: &str = "/usr/share/perl5/Dpkg/Arch.pm";
const ERRH_PM: &str = "/usr/share/perl5/Dpkg/ErrorHandling.pm";

// ---------------------------------------------------------------------
// mini regex — the subset used by cputable/ostable config.guess
// patterns: literals, `.`, `*`, `?`, `[^x]`/`[abc]` classes, `(...)`
// groups with `|` alternation and `?`/`*` postfixes.  Full-string
// match.  `.` does not match `\n` (no /s modifier).
// ---------------------------------------------------------------------

#[derive(Debug)]
enum Node {
    Bol,
    Eol,
    Char(u8),
    Any,
    Class { neg: bool, set: Vec<(u8, u8)> },
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Star(Box<Node>),
    Opt(Box<Node>),
}

struct ReParser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> ReParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn eat(&mut self) -> Option<u8> {
        let c = self.peek();
        if c.is_some() {
            self.i += 1;
        }
        c
    }

    fn parse_alt(&mut self) -> Node {
        let mut parts = vec![self.parse_seq()];
        while self.peek() == Some(b'|') {
            self.eat();
            parts.push(self.parse_seq());
        }
        if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            Node::Alt(parts)
        }
    }

    fn parse_seq(&mut self) -> Node {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == b')' || c == b'|' {
                break;
            }
            let mut atom = self.parse_atom();
            loop {
                match self.peek() {
                    Some(b'?') => {
                        self.eat();
                        atom = Node::Opt(Box::new(atom));
                    }
                    Some(b'*') => {
                        self.eat();
                        atom = Node::Star(Box::new(atom));
                    }
                    _ => break,
                }
            }
            items.push(atom);
        }
        if items.len() == 1 {
            items.pop().unwrap()
        } else {
            Node::Seq(items)
        }
    }

    fn parse_atom(&mut self) -> Node {
        match self.eat() {
            Some(b'^') => Node::Bol,
            Some(b'$') => Node::Eol,
            Some(b'.') => Node::Any,
            Some(b'(') => {
                let n = self.parse_alt();
                if self.peek() == Some(b')') {
                    self.eat();
                }
                n
            }
            Some(b'[') => self.parse_class(),
            Some(c) => Node::Char(c),
            None => Node::Seq(vec![]),
        }
    }

    fn parse_class(&mut self) -> Node {
        let mut neg = false;
        if self.peek() == Some(b'^') {
            neg = true;
            self.eat();
        }
        let mut set = Vec::new();
        let mut first = true;
        while let Some(c) = self.peek() {
            if c == b']' && !first {
                self.eat();
                break;
            }
            first = false;
            let lo = if c == b'\\' {
                self.eat();
                self.eat().unwrap_or(b'\\')
            } else {
                self.eat().unwrap()
            };
            if self.peek() == Some(b'-') && self.b.get(self.i + 1).is_some_and(|n| *n != b']') {
                self.eat();
                let hi = self.eat().unwrap_or(b'-');
                set.push((lo, hi));
            } else {
                set.push((lo, lo));
            }
        }
        Node::Class { neg, set }
    }
}

/// All positions reachable after matching `node` at `pos`.
fn node_positions(node: &Node, s: &[u8], pos: usize, out: &mut Vec<usize>) {
    match node {
        Node::Bol => {
            if pos == 0 {
                out.push(pos);
            }
        }
        Node::Eol => {
            if pos == s.len() {
                out.push(pos);
            }
        }
        Node::Char(c) => {
            if pos < s.len() && s[pos] == *c {
                out.push(pos + 1);
            }
        }
        Node::Any => {
            if pos < s.len() && s[pos] != b'\n' {
                out.push(pos + 1);
            }
        }
        Node::Class { neg, set } => {
            if pos < s.len() {
                let b = s[pos];
                let inside = set.iter().any(|(lo, hi)| *lo <= b && b <= *hi);
                if inside != *neg {
                    out.push(pos + 1);
                }
            }
        }
        Node::Seq(items) => seq_positions(items, 0, s, pos, out),
        Node::Alt(parts) => {
            for p in parts {
                node_positions(p, s, pos, out);
            }
        }
        Node::Opt(inner) => {
            out.push(pos);
            node_positions(inner, s, pos, out);
        }
        Node::Star(inner) => {
            let mut seen = vec![pos];
            let mut frontier = vec![pos];
            while let Some(p) = frontier.pop() {
                let mut next = Vec::new();
                node_positions(inner, s, p, &mut next);
                for q in next {
                    if !seen.contains(&q) {
                        seen.push(q);
                        frontier.push(q);
                    }
                }
            }
            out.extend(seen);
        }
    }
}

fn seq_positions(items: &[Node], idx: usize, s: &[u8], pos: usize, out: &mut Vec<usize>) {
    if idx == items.len() {
        out.push(pos);
        return;
    }
    let mut mids = Vec::new();
    node_positions(&items[idx], s, pos, &mut mids);
    for m in mids {
        seq_positions(items, idx + 1, s, m, out);
    }
}

/// perl `=~ /^pattern$/`.
fn re_full_match(pattern: &str, text: &str) -> bool {
    let mut p = ReParser {
        b: pattern.as_bytes(),
        i: 0,
    };
    let node = p.parse_alt();
    let mut out = Vec::new();
    node_positions(&node, text.as_bytes(), 0, &mut out);
    out.contains(&text.len())
}

// ---------------------------------------------------------------------
// Dpkg::Arch data tables — loaded lazily at run time
// ---------------------------------------------------------------------

fn datadir() -> String {
    match std::env::var("DPKG_DATADIR") {
        Ok(d) => d,
        Err(_) => "/usr/share/dpkg".into(),
    }
}

/// `_load_table` row filter: `m/^(?!\#)(\S+)\s+(\S+).../` — first char
/// must not be `#`; fields are non-space runs.
fn table_fields(line: &str, n: usize) -> Option<Vec<String>> {
    let b = line.as_bytes();
    if b.first() == Some(&b'#') {
        return None;
    }
    let mut it = line.split_whitespace();
    let mut v = Vec::with_capacity(n);
    for _ in 0..n {
        v.push(it.next()?.to_string());
    }
    Some(v)
}

fn load_table(prog: &str, name: &str) -> String {
    let path = format!("{}/{name}", datadir());
    match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            let es = match e.kind() {
                std::io::ErrorKind::NotFound => "No such file or directory".to_string(),
                _ => e.to_string(),
            };
            syserr(prog, &format!("cannot open {name}"), &es);
        }
    }
}

/// perl `chomp` — remove a single trailing "\n".
fn chomp(s: &mut String) {
    if s.ends_with('\n') {
        s.pop();
    }
}

/// Tables load lazily like perl's `_load_*` functions — each file is
/// opened on first use so a missing file errors only when that table
/// is actually needed.
type CpuRow = (String, String, String, String, String);
type OsRow = (String, String, String);

struct Tables {
    cpus: OnceLock<Vec<CpuRow>>,
    oss: OnceLock<Vec<OsRow>>,
    abibits: OnceLock<HashMap<String, String>>,
    /// (arch_to_tuple, tuple_to_arch)
    tuple: OnceLock<(HashMap<String, String>, HashMap<String, String>)>,
}

static TABLES: OnceLock<Tables> = OnceLock::new();
static PROG: OnceLock<String> = OnceLock::new();

fn tables(prog: &str) -> &'static Tables {
    let _ = PROG.set(prog.to_string());
    TABLES.get_or_init(|| Tables {
        cpus: OnceLock::new(),
        oss: OnceLock::new(),
        abibits: OnceLock::new(),
        tuple: OnceLock::new(),
    })
}

impl Tables {
    fn prog() -> &'static str {
        PROG.get()
            .map(|s| s.as_str())
            .unwrap_or("dpkg-architecture")
    }

    /// `_load_cputable` — file order preserved.
    fn cpus(&self) -> &Vec<CpuRow> {
        self.cpus.get_or_init(|| {
            load_table(Self::prog(), "cputable")
                .lines()
                .filter_map(|l| table_fields(l, 5))
                .map(|f| {
                    (
                        f[0].clone(),
                        f[1].clone(),
                        f[2].clone(),
                        f[3].clone(),
                        f[4].clone(),
                    )
                })
                .collect()
        })
    }

    /// `_load_ostable` — file order preserved.
    fn oss(&self) -> &Vec<OsRow> {
        self.oss.get_or_init(|| {
            load_table(Self::prog(), "ostable")
                .lines()
                .filter_map(|l| table_fields(l, 3))
                .map(|f| (f[0].clone(), f[1].clone(), f[2].clone()))
                .collect()
        })
    }

    /// `_load_abitable`.
    fn abibits(&self) -> &HashMap<String, String> {
        self.abibits.get_or_init(|| {
            load_table(Self::prog(), "abitable")
                .lines()
                .filter_map(|l| table_fields(l, 2))
                .map(|f| (f[0].clone(), f[1].clone()))
                .collect()
        })
    }

    /// `_load_tupletable` — expands `<cpu>` rows in cputable order,
    /// first-wins on either map direction; non-`<cpu>` rows overwrite.
    fn tuple(&self) -> &(HashMap<String, String>, HashMap<String, String>) {
        self.tuple.get_or_init(|| {
            let mut arch_to_tuple = HashMap::new();
            let mut tuple_to_arch = HashMap::new();
            let cpus = self.cpus();
            for line in load_table(Self::prog(), "tupletable").lines() {
                let Some(f) = table_fields(line, 2) else {
                    continue;
                };
                let (dt, da) = (f[0].as_str(), f[1].as_str());
                if dt.contains("<cpu>") {
                    for (cpu, ..) in cpus {
                        // s/<cpu>/$_cpu/ — first occurrence only
                        let d = dt.replacen("<cpu>", cpu, 1);
                        let a = da.replacen("<cpu>", cpu, 1);
                        if arch_to_tuple.contains_key(&a) || tuple_to_arch.contains_key(&d) {
                            continue;
                        }
                        arch_to_tuple.insert(a.clone(), d.clone());
                        tuple_to_arch.insert(d, a);
                    }
                } else {
                    arch_to_tuple.insert(da.to_string(), dt.to_string());
                    tuple_to_arch.insert(dt.to_string(), da.to_string());
                }
            }
            (arch_to_tuple, tuple_to_arch)
        })
    }
}

// ---------------------------------------------------------------------
// perl split /-/, $s, LIMIT — literal dash, positive limit keeps
// trailing empties; empty input yields an empty list.
// ---------------------------------------------------------------------

fn perl_split_dash(s: &str, limit: usize) -> Vec<String> {
    if s.is_empty() {
        return Vec::new();
    }
    s.splitn(limit, '-').map(|p| p.to_string()).collect()
}

// ---------------------------------------------------------------------
// Dpkg::Arch functions — Option<T> models perl's empty-list/undef
// returns; callers that stringify warn via the uninit() sites below.
// ---------------------------------------------------------------------

/// A debian arch tuple as a perl list: 0-4 elements
/// (abi, libc, os, cpu); missing elements are undef to callers.
type DebTuple = Vec<String>;

fn tup_get(t: &DebTuple, i: usize) -> Option<&str> {
    t.get(i).map(|s| s.as_str())
}

/// `debarch_to_debtuple($arch)` in list context → tuple list
/// (empty on miss; split /-/, $tuple, 4 keeps 1-4 fields).
fn debarch_to_debtuple(t: &Tables, arch: &str) -> DebTuple {
    let mut a = arch.to_string();
    // /^linux-([^-]*)/ — strip `linux-` + run of non-dash chars
    if let Some(rest) = a.strip_prefix("linux-") {
        let end = rest.find('-').unwrap_or(rest.len());
        a = rest[..end].to_string();
    }
    match t.tuple().0.get(&a) {
        Some(tuple) => perl_split_dash(tuple, 4),
        None => Vec::new(),
    }
}

/// `gnutriplet_to_debtuple($gnu)` → tuple list or empty.
fn gnutriplet_to_debtuple(t: &Tables, gnu: &str) -> DebTuple {
    if gnu.is_empty() {
        return Vec::new();
    }
    let Some((gnu_cpu, gnu_os)) = gnu.split_once('-') else {
        return Vec::new();
    };
    if gnu_os.is_empty() {
        return Vec::new();
    }
    let Some(cpu) = t
        .cpus()
        .iter()
        .find(|(_, _, re, ..)| re_full_match(re, gnu_cpu))
        .map(|(n, ..)| n.clone())
    else {
        return Vec::new();
    };
    let Some(os_key) = t
        .oss()
        .iter()
        .find(|(_, _, re)| re_full_match(&format!("^(.*-)?{re}$"), gnu_os))
        .map(|(n, ..)| n.clone())
    else {
        return Vec::new();
    };
    // (split(/-/, $os, 3), $cpu)
    let mut v = perl_split_dash(&os_key, 3);
    v.push(cpu);
    v
}

/// `debtuple_to_gnutriplet(@)` — all four params must be defined.
fn debtuple_to_gnutriplet(t: &Tables, tup: &DebTuple) -> Option<String> {
    if tup.len() != 4 {
        return None;
    }
    let cpu = t
        .cpus()
        .iter()
        .find(|(n, ..)| *n == tup[3])
        .map(|(_, g, ..)| g)?;
    let oskey = format!("{}-{}-{}", tup[0], tup[1], tup[2]);
    let osys = t
        .oss()
        .iter()
        .find(|(n, ..)| *n == oskey)
        .map(|(_, g, ..)| g)?;
    Some(format!("{cpu}-{osys}"))
}

fn debarch_to_gnutriplet(t: &Tables, arch: &str) -> Option<String> {
    debtuple_to_gnutriplet(t, &debarch_to_debtuple(t, arch))
}

/// `debtuple_to_debarch(@)` — all four params must be defined.
fn debtuple_to_debarch(t: &Tables, tup: &DebTuple) -> Option<String> {
    if tup.len() != 4 {
        return None;
    }
    let key = format!("{}-{}-{}-{}", tup[0], tup[1], tup[2], tup[3]);
    t.tuple().1.get(&key).cloned()
}

fn gnutriplet_to_debarch(t: &Tables, gnu: &str) -> Option<String> {
    debtuple_to_debarch(t, &gnutriplet_to_debtuple(t, gnu))
}

/// `debarch_to_abiattrs($arch)` → list of (bits, endian); each may be
/// undef.  Empty list when the cpu tuple field is undefined.
fn debarch_to_abiattrs(t: &Tables, arch: &str) -> Option<(Option<String>, Option<String>)> {
    let tup = debarch_to_debtuple(t, arch);
    let cpu = tup_get(&tup, 3)?;
    let abi = tup_get(&tup, 0).unwrap_or("");
    let row = t.cpus().iter().find(|(n, ..)| *n == cpu);
    let cpubits = row.map(|r| r.3.clone());
    let cpuendian = row.map(|r| r.4.clone());
    let bits = t.abibits().get(abi).cloned().or(cpubits);
    Some((bits, cpuendian))
}

/// `gnutriplet_to_multiarch($gnu)` — undef input warns at Arch.pm
/// lines 395 (split) and 397 (pattern match); returns $gnu.
fn gnutriplet_to_multiarch(gnu: Option<&str>) -> Option<String> {
    let Some(g) = gnu else {
        uninit(ARCH_PM, "gnu", "split", 395);
        uninit(ARCH_PM, "cpu", "pattern match (m//)", 397);
        return None;
    };
    let parts = perl_split_dash(g, 2);
    // split of a defined string never warns; missing fields are undef
    let cpu = parts.first().map(|s| s.as_str());
    let cdr = parts.get(1).map(|s| s.as_str());
    match cpu {
        None => {
            // $cpu =~ on undef — line 397
            uninit(ARCH_PM, "cpu", "pattern match (m//)", 397);
            Some(g.to_string())
        }
        Some(c) if re_full_match("i[4567]86", c) => Some(format!("i386-{}", cdr.unwrap_or(""))),
        Some(_) => Some(g.to_string()),
    }
}

fn debarch_to_multiarch(t: &Tables, arch: &str) -> Option<String> {
    gnutriplet_to_multiarch(debarch_to_gnutriplet(t, arch).as_deref())
}

/// `debarch_eq($a,$b)` — perl arg names $a/$b, warns at line 546.
fn debarch_eq_t(t: &Tables, a: Option<&str>, b: Option<&str>) -> bool {
    // ($a eq $b) — each undef operand warns, in order
    if a.is_none() {
        uninit(ARCH_PM, "a", "string eq", 546);
    }
    if b.is_none() {
        uninit(ARCH_PM, "b", "string eq", 546);
    }
    if a == b {
        return true;
    }
    let (ta, tb) = match (a, b) {
        (Some(x), Some(y)) => (debarch_to_debtuple(t, x), debarch_to_debtuple(t, y)),
        _ => (Vec::new(), Vec::new()),
    };
    if ta.len() != 4 || tb.len() != 4 {
        return false;
    }
    ta == tb
}

/// `debwildcard_to_debtuple($arch)` — arg named $arch, split at line 490.
fn debwildcard_to_debtuple_t(t: &Tables, arch: Option<&str>) -> DebTuple {
    let Some(a) = arch else {
        uninit(ARCH_PM, "arch", "split", 490);
        return Vec::new();
    };
    let tuple = perl_split_dash(a, 4);
    if tuple.iter().any(|p| p == "any") {
        let mut v = tuple;
        match v.len() {
            4 => v,
            3 => {
                v.insert(0, "any".into());
                v
            }
            2 => {
                v.insert(0, "any".into());
                v.insert(0, "any".into());
                v
            }
            _ => vec!["any".into(), "any".into(), "any".into(), "any".into()],
        }
    } else {
        debarch_to_debtuple(t, a)
    }
}

/// `debarch_is($real,$alias)` — warns at lines 567 (eq ×2) and via
/// debwildcard_to_debtuple line 490 (split).
fn debarch_is_t(t: &Tables, real: Option<&str>, alias: Option<&str>) -> bool {
    // ($alias eq $real or $alias eq 'any')
    if alias.is_none() {
        uninit(ARCH_PM, "alias", "string eq", 567);
    }
    if real.is_none() {
        uninit(ARCH_PM, "real", "string eq", 567);
    }
    let first = alias.is_some() && alias == real;
    if first {
        return true;
    }
    // second disjunct: $alias eq 'any' — undef warns again
    if alias.is_none() {
        uninit(ARCH_PM, "alias", "string eq", 567);
    }
    if alias == Some("any") {
        return true;
    }
    let r = real.map(|x| debarch_to_debtuple(t, x)).unwrap_or_default();
    let a = debwildcard_to_debtuple_t(t, alias);
    if r.len() != 4 || a.len() != 4 {
        return false;
    }
    let fld = |i: usize| a[i] == r[i] || a[i] == "any";
    fld(0) && fld(1) && fld(2) && fld(3)
}

/// `get_valid_arches` — ostable order outer, cputable order inner.
fn valid_arches(t: &Tables) -> Vec<String> {
    let mut out = Vec::new();
    for (os, ..) in t.oss() {
        // debtuple_to_debarch(split(/-/, $os, 3), $cpu)
        let base = perl_split_dash(os, 3);
        for (cpu, ..) in t.cpus() {
            let mut args = base.clone();
            args.push(cpu.clone());
            if let Some(a) = debtuple_to_debarch(t, &args) {
                out.push(a);
            }
        }
    }
    out
}

// ---------------------------------------------------------------------
// Dpkg::Arch environment probes
// ---------------------------------------------------------------------

/// `qx(cmd)` — captures stdout, inherits stderr.  perl picks the
/// shell when the string contains metacharacters, otherwise splits on
/// whitespace and execs directly; an exec failure yields $?=-1 and
/// leaves ENOENT in $! (verified: missing `dpkg` with a working `sh`
/// produces no "not found" shell diagnostic).
fn qx(cmd: &str) -> (Option<String>, i32) {
    const META: &str = "*?[]{}()<>~&|$;'\"`\\=#\n\t";
    let needs_shell = cmd.chars().any(|c| META.contains(c));
    let mut c = if needs_shell {
        let mut cc = std::process::Command::new("sh");
        cc.arg("-c").arg(cmd);
        cc
    } else {
        let mut it = cmd.split_whitespace();
        match it.next() {
            Some(f) => {
                let mut cc = std::process::Command::new(f);
                cc.args(it);
                cc
            }
            None => {
                // empty command: perl qx('') → empty output, status 0
                return (Some(String::new()), 0);
            }
        }
    };
    c.stdout(std::process::Stdio::piped());
    match c.spawn() {
        Err(e) => {
            note_errno(e.raw_os_error().unwrap_or(2));
            (None, -1)
        }
        Ok(mut child) => {
            let mut out = Vec::new();
            if let Some(mut so) = child.stdout.take() {
                use std::io::Read;
                let _ = so.read_to_end(&mut out);
            }
            let status = child.wait().ok();
            let mut s = String::from_utf8_lossy(&out).into_owned();
            chomp(&mut s);
            let code = status.and_then(|st| st.code()).unwrap_or(-1);
            (Some(s), code)
        }
    }
}

/// perl `$!` stringification — strerror(errno) without the Rust
/// "(os error N)" suffix.
fn errno_string() -> String {
    let n = LAST_ERRNO.load(std::sync::atomic::Ordering::Relaxed);
    let s = std::io::Error::from_raw_os_error(if n == 0 { 2 } else { n }).to_string();
    s.split(" (os error").next().unwrap_or(&s).to_string()
}

/// `get_raw_build_arch` — `qx(dpkg --print-architecture)`; syserr on
/// nonzero exit (perl `$? >> 8`).
fn raw_build_arch(prog: &str) -> String {
    let (out, code) = qx("dpkg --print-architecture");
    if code != 0 {
        // $! after failed qx: ENOENT when the program can't be exec'd,
        // otherwise whatever errno was last set — report it.
        syserr(prog, "dpkg --print-architecture failed", &errno_string());
    }
    out.unwrap_or_default()
}

/// `get_host_gnu_type` / `set_host_gnu_type` — memoized per $CC.
fn cc_name() -> String {
    match std::env::var("CC") {
        Ok(c) if !c.is_empty() => c,
        _ => "gcc".into(),
    }
}

fn cc_memo() -> &'static Mutex<HashMap<String, Option<String>>> {
    static MEMO: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    MEMO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `get_host_gnu_type` — memoized per $CC; a stored undef is treated
/// as absent (perl `defined` check) and recomputes.
fn host_gnu_type() -> Option<String> {
    let cc = cc_name();
    let mut g = cc_memo().lock().unwrap();
    if let Some(Some(v)) = g.get(&cc) {
        return Some(v.clone());
    }
    let (out, code) = qx(&format!("{cc} -dumpmachine"));
    let v = if code != 0 {
        String::new()
    } else {
        out.unwrap_or_default()
    };
    g.insert(cc.clone(), Some(v.clone()));
    Some(v)
}

fn set_host_gnu_type(val: Option<&str>) {
    cc_memo()
        .lock()
        .unwrap()
        .insert(cc_name(), val.map(|s| s.to_string()));
}

/// `get_raw_host_arch` — CC -dumpmachine → debarch; fallback build.
fn raw_host_arch(prog: &str, t: &Tables) -> String {
    let host_gnu = host_gnu_type().unwrap_or_default();
    let mut host_arch: Option<String> = None;
    if host_gnu.is_empty() {
        warning(
            prog,
            "cannot determine CC system type, falling back to default (native compilation)",
        );
    } else {
        let tup = gnutriplet_to_debtuple(t, &host_gnu);
        host_arch = debtuple_to_debarch(t, &tup);
        if host_arch.is_some() {
            set_host_gnu_type(debtuple_to_gnutriplet(t, &tup).as_deref());
        } else {
            warning(
                prog,
                &format!(
                    "unknown CC system type {}, falling back to default (native compilation)",
                    host_gnu
                ),
            );
            set_host_gnu_type(Some(""));
        }
    }
    host_arch.unwrap_or_else(|| raw_build_arch(prog))
}

// ---------------------------------------------------------------------
// normalize_options — Dpkg::Getopt, delim '-c'
// ---------------------------------------------------------------------

/// perl `exec` single-scalar shell-metachar test: any of these bytes
/// routes the command through `/bin/sh -c`. Empirically verified set —
/// space, tab, VT, FF, CR, `/` and `#% ,:@+^!-._` are NOT metachars.
fn is_shell_meta(b: u8) -> bool {
    matches!(
        b,
        b'?' | b'~'
            | b'{'
            | b'}'
            | b'['
            | b']'
            | b'*'
            | b'\\'
            | b'$'
            | b'&'
            | b'|'
            | b';'
            | b'<'
            | b'>'
            | b'('
            | b')'
            | b'`'
            | b'"'
            | b'\''
            | b'='
            | b'\n'
    )
}

fn normalize_options(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut norm = true;
    for a in args {
        if norm {
            let b = a.as_bytes();
            if b.len() >= 3 && b[0] == b'-' && b[1] != b'-' && b[1].is_ascii_alphabetic() {
                out.push(a[..2].to_string());
                out.push(a[2..].to_string());
                continue;
            }
            if let Some(rest) = a.strip_prefix("--") {
                if let Some(eq) = rest.find('=') {
                    if eq > 0 {
                        out.push(a[..eq + 2].to_string());
                        out.push(a[eq + 3..].to_string());
                        continue;
                    }
                }
            }
            if a == "-c" {
                norm = false;
            }
        }
        out.push(a.clone());
    }
    out
}

// ---------------------------------------------------------------------
// the script
// ---------------------------------------------------------------------

const PROGVERSION: &str = "1.22.6";

mod info {
    pub const BUILD_ARCH_NAME: u32 = 0b00001;
    pub const BUILD_ARCH_TUPLE: u32 = 0b00010;
    pub const BUILD_ARCH_ATTR: u32 = 0b00100;
    pub const BUILD_MULTIARCH: u32 = 0b01000;
    pub const BUILD_GNU_TUPLE: u32 = 0b10000;
    pub const HOST_ARCH_NAME: u32 = 0b0000100000;
    pub const HOST_ARCH_TUPLE: u32 = 0b0001000000;
    pub const HOST_ARCH_ATTR: u32 = 0b0010000000;
    pub const HOST_MULTIARCH: u32 = 0b0100000000;
    pub const HOST_GNU_TUPLE: u32 = 0b1000000000;
    pub const TARGET_ARCH_NAME: u32 = 0b000010000000000;
    pub const TARGET_ARCH_TUPLE: u32 = 0b000100000000000;
    pub const TARGET_ARCH_ATTR: u32 = 0b001000000000000;
    pub const TARGET_MULTIARCH: u32 = 0b010000000000000;
    pub const TARGET_GNU_TUPLE: u32 = 0b100000000000000;
}

use info::*;

fn arch_var_bits(name: &str) -> Option<u32> {
    for (prefix, n, t, a, m, g) in [
        (
            "DEB_BUILD_",
            BUILD_ARCH_NAME,
            BUILD_ARCH_TUPLE,
            BUILD_ARCH_ATTR,
            BUILD_MULTIARCH,
            BUILD_GNU_TUPLE,
        ),
        (
            "DEB_HOST_",
            HOST_ARCH_NAME,
            HOST_ARCH_TUPLE,
            HOST_ARCH_ATTR,
            HOST_MULTIARCH,
            HOST_GNU_TUPLE,
        ),
        (
            "DEB_TARGET_",
            TARGET_ARCH_NAME,
            TARGET_ARCH_TUPLE,
            TARGET_ARCH_ATTR,
            TARGET_MULTIARCH,
            TARGET_GNU_TUPLE,
        ),
    ] {
        if let Some(rest) = name.strip_prefix(prefix) {
            return Some(match rest {
                "ARCH" => n,
                "ARCH_ABI" | "ARCH_LIBC" | "ARCH_OS" | "ARCH_CPU" => n | t,
                "ARCH_BITS" | "ARCH_ENDIAN" => n | a,
                "MULTIARCH" => n | m,
                "GNU_CPU" | "GNU_SYSTEM" | "GNU_TYPE" => n | g,
                _ => return None,
            });
        }
    }
    None
}

const ARCH_VAR_NAMES: &[&str] = &[
    "DEB_BUILD_ARCH",
    "DEB_BUILD_ARCH_ABI",
    "DEB_BUILD_ARCH_LIBC",
    "DEB_BUILD_ARCH_OS",
    "DEB_BUILD_ARCH_CPU",
    "DEB_BUILD_ARCH_BITS",
    "DEB_BUILD_ARCH_ENDIAN",
    "DEB_BUILD_MULTIARCH",
    "DEB_BUILD_GNU_CPU",
    "DEB_BUILD_GNU_SYSTEM",
    "DEB_BUILD_GNU_TYPE",
    "DEB_HOST_ARCH",
    "DEB_HOST_ARCH_ABI",
    "DEB_HOST_ARCH_LIBC",
    "DEB_HOST_ARCH_OS",
    "DEB_HOST_ARCH_CPU",
    "DEB_HOST_ARCH_BITS",
    "DEB_HOST_ARCH_ENDIAN",
    "DEB_HOST_MULTIARCH",
    "DEB_HOST_GNU_CPU",
    "DEB_HOST_GNU_SYSTEM",
    "DEB_HOST_GNU_TYPE",
    "DEB_TARGET_ARCH",
    "DEB_TARGET_ARCH_ABI",
    "DEB_TARGET_ARCH_LIBC",
    "DEB_TARGET_ARCH_OS",
    "DEB_TARGET_ARCH_CPU",
    "DEB_TARGET_ARCH_BITS",
    "DEB_TARGET_ARCH_ENDIAN",
    "DEB_TARGET_MULTIARCH",
    "DEB_TARGET_GNU_CPU",
    "DEB_TARGET_GNU_SYSTEM",
    "DEB_TARGET_GNU_TYPE",
];

fn all_arch_vars() -> HashMap<String, u32> {
    ARCH_VAR_NAMES
        .iter()
        .filter_map(|k| arch_var_bits(k).map(|b| (k.to_string(), b)))
        .collect()
}

fn usage_text(prog: &str) -> String {
    let head = format!("Usage: {prog} [<option>\u{2026}] [<command>]\n");
    head + concat!(
        "\n",
        "Commands:\n",
        "  -l, --list                list variables (default).\n",
        "  -L, --list-known          list valid architectures (matching some criteria).\n",
        "  -e, --equal <arch>        compare with host Debian architecture.\n",
        "  -i, --is <arch-wildcard>  match against host Debian architecture.\n",
        "  -q, --query <variable>    prints only the value of <variable>.\n",
        "  -s, --print-set           print command to set environment variables.\n",
        "  -u, --print-unset         print command to unset environment variables.\n",
        "  -c, --command <command>   set environment and run the command in it.\n",
        "  -?, --help                show this help message.\n",
        "      --version             show the version.\n",
        "\n",
        "Options:\n",
        "  -a, --host-arch <arch>    set host Debian architecture.\n",
        "  -t, --host-type <type>    set host GNU system type.\n",
        "  -A, --target-arch <arch>  set target Debian architecture.\n",
        "  -T, --target-type <type>  set target GNU system type.\n",
        "  -W, --match-wildcard <arch-wildcard>\n",
        "                            restrict architecture list matching <arch-wildcard>.\n",
        "  -B, --match-bits <arch-bits>\n",
        "                            restrict architecture list matching <arch-bits>.\n",
        "  -E, --match-endian <arch-endian>\n",
        "                            restrict architecture list matching <arch-endian>.\n",
        "      --print-format <format>\n",
        "                            use <format> for --print-set and --print-unset,\n",
        "                              allowed values: shell (default), make.\n",
        "  -f, --force               force flag (override variables set in environment).\n"
    )
}

fn version_text(prog: &str) -> String {
    format!(
        "Debian {prog} version {PROGVERSION}.\n\
\n\
This is free software; see the GNU General Public License version 2 or\n\
later for copying conditions. There is NO warranty.\n"
    )
}

/// perl `shift` past the end of @ARGV yields undef; '' is the
/// initialized default.  Model: Some(str) defined, None undef.
#[derive(Clone)]
struct PVal(Option<String>);

impl PVal {
    fn empty() -> Self {
        PVal(Some(String::new()))
    }
    fn s(&self) -> &str {
        self.0.as_deref().unwrap_or("")
    }
    fn is_undef(&self) -> bool {
        self.0.is_none()
    }
    fn opt(&self) -> Option<&str> {
        self.0.as_deref()
    }
    /// Perl truthiness: defined, non-empty, not "0".
    fn truthy(&self) -> bool {
        matches!(&self.0, Some(v) if !v.is_empty() && v != "0")
    }
}

/// `($a ne '' && $b eq '')` style comparisons that warn on undef.
fn perl_ne(file: &str, var: &str, v: &PVal, op_line: u32) -> bool {
    if v.is_undef() {
        uninit(file, var, "string ne", op_line);
    }
    !v.s().is_empty()
}
fn perl_eq(file: &str, var: &str, v: &PVal, op_line: u32) -> bool {
    if v.is_undef() {
        uninit(file, var, "string eq", op_line);
    }
    v.s().is_empty()
}

fn check_arch_coherency(prog: &str, file: &str, arch: &PVal, gnu_type: &PVal) -> (PVal, PVal) {
    let mut arch = arch.clone();
    let mut gnu_type = gnu_type.clone();

    // line 80: if ($arch ne '' && $gnu_type eq '')
    if perl_ne(file, "arch", &arch, 80) && perl_eq(file, "gnu_type", &gnu_type, 80) {
        match debarch_to_gnutriplet(tables(prog), arch.s()) {
            Some(g) => gnu_type = PVal(Some(g)),
            None => error(
                prog,
                &format!(
                    "unknown Debian architecture {}, you must specify GNU system type, too",
                    arch.s()
                ),
            ),
        }
    }

    // line 87: if ($gnu_type ne '' && $arch eq '')
    if perl_ne(file, "gnu_type", &gnu_type, 87) && perl_eq(file, "arch", &arch, 87) {
        match gnutriplet_to_debarch(tables(prog), gnu_type.s()) {
            Some(a) => arch = PVal(Some(a)),
            None => error(
                prog,
                &format!(
                    "unknown GNU system type {}, you must specify Debian architecture, too",
                    gnu_type.s()
                ),
            ),
        }
    }

    // line 94: if ($gnu_type ne '' && $arch ne '')
    if perl_ne(file, "gnu_type", &gnu_type, 94) && perl_ne(file, "arch", &arch, 94) {
        match debarch_to_gnutriplet(tables(prog), arch.s()) {
            Some(dfl) => {
                if dfl != gnu_type.s() {
                    warning(
                        prog,
                        &format!(
                            "default GNU system type {} for Debian arch {} does not match specified GNU system type {}",
                            dfl,
                            arch.s(),
                            gnu_type.s()
                        ),
                    );
                }
            }
            None => error(
                prog,
                &format!(
                    "unknown default GNU system type for Debian architecture {}",
                    arch.s()
                ),
            ),
        }
    }
    (arch, gnu_type)
}

/// `$v{K}` access in string context — warns on undef at the given site.
fn vstr(v: &HashMap<String, Option<String>>, k: &str, file: &str, line: u32) -> String {
    match v.get(k) {
        Some(Some(s)) => s.clone(),
        Some(None) => {
            // stored undef SV -> named warning
            uninit(
                file,
                &format!("v{{\"{k}\"}}"),
                "concatenation (.) or string",
                line,
            );
            String::new()
        }
        None => {
            // absent key -> fetch miss -> unnamed warning
            let _ = writeln!(
                std::io::stderr(),
                "Use of uninitialized value in concatenation (.) or string at {file} line {line}."
            );
            String::new()
        }
    }
}

/// Return the native Debian host architecture string (e.g., `"amd64"`).
pub fn native_arch() -> Result<String, String> {
    let t = tables("dpkg-architecture");
    let arch = raw_host_arch("dpkg-architecture", t);
    if arch.is_empty() {
        Err("unable to determine host architecture".to_string())
    } else {
        Ok(arch)
    }
}

/// Match a Debian architecture wildcard pattern `pat` against `arch`.
pub fn wildcard_match(pat: &str, arch: &str) -> bool {
    let t = tables("dpkg-architecture");
    debarch_is_t(t, Some(arch), Some(pat))
}

// ---------------------------------------------------------------------
// Public architecture helpers for sibling components.
// ---------------------------------------------------------------------

/// `get_build_arch` — non-empty `DEB_BUILD_ARCH` else raw build arch.
pub fn get_build_arch() -> String {
    match std::env::var("DEB_BUILD_ARCH") {
        Ok(v) if !v.is_empty() => v,
        _ => raw_build_arch("dpkg-architecture"),
    }
}

/// `get_host_arch` — non-empty `DEB_HOST_ARCH` else raw host arch.
pub fn get_host_arch() -> String {
    match std::env::var("DEB_HOST_ARCH") {
        Ok(v) if !v.is_empty() => v,
        _ => {
            let t = tables("dpkg-architecture");
            raw_host_arch("dpkg-architecture", t)
        }
    }
}

/// Map an architecture name to its GNU triplet.
pub fn arch_to_gnutriplet(arch: &str) -> Option<String> {
    let t = tables("dpkg-architecture");
    debarch_to_gnutriplet(t, arch)
}

/// Map an architecture name to its multiarch directory name.
pub fn arch_to_multiarch(arch: &str) -> Option<String> {
    let t = tables("dpkg-architecture");
    debarch_to_multiarch(t, arch)
}

/// Map a GNU triplet to its multiarch directory name.
pub fn gnu_to_multiarch(gnu: &str) -> Option<String> {
    gnutriplet_to_multiarch(Some(gnu))
}

/// `debarch_eq($a, $b)` — Debian architecture equality (tuple compare).
pub fn debarch_eq(a: &str, b: &str) -> bool {
    let t = tables("dpkg-architecture");
    debarch_eq_t(t, Some(a), Some(b))
}

/// `debarch_is($real, $alias)` — wildcard architecture match.
pub fn debarch_is(real: &str, alias: &str) -> bool {
    let t = tables("dpkg-architecture");
    debarch_is_t(t, Some(real), Some(alias))
}

/// `debarch_is_wildcard($arch)` — true for `any`-containing patterns.
pub fn debarch_is_wildcard(arch: &str) -> bool {
    if arch == "all" {
        return false;
    }
    let t = tables("dpkg-architecture");
    let tup = debwildcard_to_debtuple_t(t, Some(arch));
    tup.len() == 4 && tup.iter().any(|p| p == "any")
}

/// `debarch_is_illegal($arch, %opts)` — `positive` rejects `!`-negated.
pub fn debarch_is_illegal(arch: &str, positive: bool) -> bool {
    fn legal_body(s: &str) -> bool {
        let mut c = s.chars();
        match c.next() {
            Some(c) if c.is_ascii_alphanumeric() => {}
            _ => return false,
        }
        c.all(|c| c.is_ascii_alphanumeric() || c == '-')
    }
    if positive {
        !legal_body(arch)
    } else {
        // ^!?[a-zA-Z0-9][a-zA-Z0-9-]*$ — at most one leading '!'.
        let body = arch.strip_prefix('!').unwrap_or(arch);
        !legal_body(body)
    }
}

/// `debarch_list_parse($arch_list)` — split on space, validate each.
pub fn debarch_list_parse(arch_list: &str) -> Result<Vec<String>, String> {
    let list: Vec<String> = arch_list.split(' ').map(|s| s.to_string()).collect();
    for arch in &list {
        if debarch_is_illegal(arch, false) {
            return Err(format!("'{arch}' is not a legal architecture"));
        }
    }
    Ok(list)
}

/// Return ABI attributes, when the architecture defines them.
pub fn arch_abiattrs(arch: &str) -> (Option<String>, Option<String>) {
    let t = tables("dpkg-architecture");
    debarch_to_abiattrs(t, arch).unwrap_or((None, None))
}

/// Check whether an architecture matches a positive or negated filter list.
/// A single leading `!` negates an entry; first decisive match wins.
pub fn arch_is_concerned(host_arch: &str, arches: &[String]) -> bool {
    let t = tables("dpkg-architecture");
    let mut seen_arch = false;
    for arch in arches {
        let a = arch.to_lowercase();
        if let Some(not_arch) = a.strip_prefix('!') {
            if debarch_is_t(t, Some(host_arch), Some(not_arch)) {
                seen_arch = false;
                break;
            }
            // !arch includes by default all other arches unless they
            // also appear in a !otherarch
            seen_arch = true;
        } else if debarch_is_t(t, Some(host_arch), Some(&a)) {
            seen_arch = true;
            break;
        }
    }
    seen_arch
}

pub fn run(args_in: &[String], argv0: &str) -> i32 {
    let prog = progname(argv0);
    let file = script_path(argv0);
    let t = tables(&prog);
    let args = normalize_options(args_in);

    let mut req_vars = all_arch_vars();
    let mut req_info: u32 = 0;
    let mut req_host_arch = PVal::empty();
    let mut req_host_gnu_type = PVal::empty();
    let mut req_target_arch = PVal::empty();
    let mut req_target_gnu_type = PVal::empty();
    let mut req_eq_arch = PVal::empty();
    let mut req_is_arch = PVal::empty();
    let mut req_match_wildcard = PVal::empty();
    let mut req_match_bits = PVal::empty();
    let mut req_match_endian = PVal::empty();
    let mut req_variable_to_print: Option<String> = None;
    let mut action = "list".to_string();
    let mut force = false;
    let mut print_format = "shell".to_string();
    let mut command_args: Vec<String> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        // shift consumes the option; the value is the NEXT arg or undef
        macro_rules! shift_val {
            () => {{
                i += 1;
                if i < args.len() {
                    PVal(Some(args[i].clone()))
                } else {
                    PVal(None)
                }
            }};
        }
        match arg {
            "-a" | "--host-arch" => req_host_arch = shift_val!(),
            "-t" | "--host-type" => req_host_gnu_type = shift_val!(),
            "-A" | "--target-arch" => req_target_arch = shift_val!(),
            "-T" | "--target-type" => req_target_gnu_type = shift_val!(),
            "-W" | "--match-wildcard" => req_match_wildcard = shift_val!(),
            "-B" | "--match-bits" => req_match_bits = shift_val!(),
            "-E" | "--match-endian" => req_match_endian = shift_val!(),
            "-e" | "--equal" => {
                req_eq_arch = shift_val!();
                req_vars = [("DEB_HOST_ARCH".to_string(), HOST_ARCH_NAME)]
                    .into_iter()
                    .collect();
                action = "equal".into();
            }
            "-i" | "--is" => {
                req_is_arch = shift_val!();
                req_vars = [("DEB_HOST_ARCH".to_string(), HOST_ARCH_NAME)]
                    .into_iter()
                    .collect();
                action = "is".into();
            }
            "-u" | "--print-unset" => {
                req_vars = HashMap::new();
                action = "print-unset".into();
            }
            "-l" | "--list" => action = "list".into(),
            "-s" | "--print-set" => {
                req_vars = all_arch_vars();
                action = "print-set".into();
            }
            "--print-format" => {
                let f = shift_val!();
                let fs = f.s();
                if fs != "shell" && fs != "make" {
                    if f.is_undef() {
                        uninit(&file, "print_format", "exists", 225);
                        uninit(ERRH_PM, "args[0]", "sprintf", 193);
                    }
                    error(&prog, &format!("{fs} is not a supported print format"));
                }
                print_format = fs.to_string();
            }
            "-f" | "--force" => force = true,
            "-q" | "--query" => {
                let varname = shift_val!();
                let vn = varname.s();
                if arch_var_bits(vn).is_none() {
                    if varname.is_undef() {
                        uninit(&file, "varname", "exists", 231);
                        uninit(ERRH_PM, "args[0]", "sprintf", 193);
                    }
                    error(&prog, &format!("{vn} is not a supported variable name"));
                }
                req_variable_to_print = Some(vn.to_string());
                req_vars = [(vn.to_string(), arch_var_bits(vn).unwrap())]
                    .into_iter()
                    .collect();
                action = "query".into();
            }
            "-c" | "--command" => {
                action = "command".into();
                command_args = args[i + 1..].to_vec();
                break;
            }
            "-L" | "--list-known" => {
                req_vars = HashMap::new();
                action = "list-known".into();
            }
            "-?" | "--help" => {
                print!("{}", usage_text(&prog));
                return 0;
            }
            "--version" => {
                print!("{}", version_text(&prog));
                return 0;
            }
            other => usageerr(&prog, &format!("unknown option '{other}'")),
        }
        i += 1;
    }

    // environment pass: for each required var, non-empty env wins
    // unless -f; otherwise the info bits accumulate into req_info.
    let mut v: HashMap<String, Option<String>> = HashMap::new();
    let mut needed: HashMap<String, u32> = HashMap::new();
    for (k, bits) in &req_vars {
        match std::env::var(k) {
            Ok(e) if !e.is_empty() && !force => {
                v.insert(k.clone(), Some(e));
            }
            _ => {
                req_info |= bits;
                needed.insert(k.clone(), *bits);
            }
        }
    }
    // req_vars is dead after the env pass in perl too (only
    // req_info/%v matter downstream).
    let _ = needed;

    let needs = |bits: u32| (req_info & bits) == bits;

    // ---- build variables ----
    if needs(BUILD_ARCH_NAME) {
        let a = raw_build_arch(&prog);
        v.insert("DEB_BUILD_ARCH".into(), Some(a.clone()));
        if needs(BUILD_ARCH_TUPLE) {
            let tp = debarch_to_debtuple(t, &a);
            for (k, i) in [
                ("DEB_BUILD_ARCH_ABI", 0usize),
                ("DEB_BUILD_ARCH_LIBC", 1),
                ("DEB_BUILD_ARCH_OS", 2),
                ("DEB_BUILD_ARCH_CPU", 3),
            ] {
                v.insert(k.into(), tp.get(i).cloned());
            }
        }
        if needs(BUILD_ARCH_ATTR) {
            let (bits, endian) = debarch_to_abiattrs(t, &a).unwrap_or((None, None));
            v.insert("DEB_BUILD_ARCH_BITS".into(), bits);
            v.insert("DEB_BUILD_ARCH_ENDIAN".into(), endian);
        }
        if needs(BUILD_MULTIARCH) {
            v.insert("DEB_BUILD_MULTIARCH".into(), debarch_to_multiarch(t, &a));
        }
        if needs(BUILD_GNU_TUPLE) {
            let gt = debarch_to_gnutriplet(t, &a);
            v.insert("DEB_BUILD_GNU_TYPE".into(), gt.clone());
            // split(/-/, $v{GNU_TYPE}, 2) at line 281 — undef warns
            let parts = match &gt {
                Some(s) => perl_split_dash(s, 2),
                None => {
                    uninit(&file, "v{\"DEB_BUILD_GNU_TYPE\"}", "split", 281);
                    Vec::new()
                }
            };
            v.insert("DEB_BUILD_GNU_CPU".into(), parts.first().cloned());
            v.insert("DEB_BUILD_GNU_SYSTEM".into(), parts.get(1).cloned());
        }
    }

    // ---- host variables ----
    let (req_host_arch, req_host_gnu_type) =
        check_arch_coherency(&prog, &file, &req_host_arch, &req_host_gnu_type);

    if needs(HOST_ARCH_NAME) {
        let a = if !req_host_arch.s().is_empty() {
            req_host_arch.s().to_string()
        } else {
            raw_host_arch(&prog, t)
        };
        v.insert("DEB_HOST_ARCH".into(), Some(a.clone()));
        if needs(HOST_ARCH_TUPLE) {
            let tp = debarch_to_debtuple(t, &a);
            for (k, i) in [
                ("DEB_HOST_ARCH_ABI", 0usize),
                ("DEB_HOST_ARCH_LIBC", 1),
                ("DEB_HOST_ARCH_OS", 2),
                ("DEB_HOST_ARCH_CPU", 3),
            ] {
                v.insert(k.into(), tp.get(i).cloned());
            }
        }
        if needs(HOST_ARCH_ATTR) {
            let (bits, endian) = debarch_to_abiattrs(t, &a).unwrap_or((None, None));
            v.insert("DEB_HOST_ARCH_BITS".into(), bits);
            v.insert("DEB_HOST_ARCH_ENDIAN".into(), endian);
        }
        if needs(HOST_MULTIARCH) {
            v.insert("DEB_HOST_MULTIARCH".into(), debarch_to_multiarch(t, &a));
        }
        if needs(HOST_GNU_TUPLE) {
            let gt = if perl_eq(&file, "req_host_gnu_type", &req_host_gnu_type, 306) {
                debarch_to_gnutriplet(t, &a)
            } else {
                Some(req_host_gnu_type.s().to_string())
            };
            v.insert("DEB_HOST_GNU_TYPE".into(), gt.clone());
            let parts = match &gt {
                Some(s) => perl_split_dash(s, 2),
                None => {
                    uninit(&file, "v{\"DEB_HOST_GNU_TYPE\"}", "split", 311);
                    Vec::new()
                }
            };
            v.insert("DEB_HOST_GNU_CPU".into(), parts.first().cloned());
            v.insert("DEB_HOST_GNU_SYSTEM".into(), parts.get(1).cloned());
            // line ~317: compare vs CC -dumpmachine (memoized)
            // warning(...) if ($host_gnu_type ne '') &&
            //     ($host_gnu_type ne $v{DEB_HOST_GNU_TYPE});
            let cc_type = host_gnu_type();
            let mut proceed = false;
            match &cc_type {
                // undef $host_gnu_type ne '' — warns, compares equal
                None => uninit(&file, "host_gnu_type", "string ne", 318),
                Some(s) if !s.is_empty() => proceed = true,
                Some(_) => {}
            }
            if proceed {
                let cc = cc_type.as_deref().unwrap_or("");
                let ne = match v.get("DEB_HOST_GNU_TYPE") {
                    Some(Some(sv)) => cc != sv,
                    Some(None) => {
                        uninit(&file, "v{\"DEB_HOST_GNU_TYPE\"}", "string ne", 318);
                        true
                    }
                    None => {
                        uninit(&file, "DEB_HOST_GNU_TYPE", "string ne", 318);
                        true
                    }
                };
                if ne {
                    let gts = vstr(&v, "DEB_HOST_GNU_TYPE", &file, 317);
                    warning(
                        &prog,
                        &format!(
                            "specified GNU system type {} does not match CC system type {}, try setting a correct CC environment variable",
                            gts, cc
                        ),
                    );
                }
            }
        }
    }

    // ---- target variables ----
    let (req_target_arch, req_target_gnu_type) =
        check_arch_coherency(&prog, &file, &req_target_arch, &req_target_gnu_type);

    if needs(TARGET_ARCH_NAME) {
        let a = if !req_target_arch.s().is_empty() {
            req_target_arch.s().to_string()
        } else if let Some(h) = v.get("DEB_HOST_ARCH").and_then(|x| x.clone()) {
            h
        } else if !req_host_arch.s().is_empty() {
            req_host_arch.s().to_string()
        } else {
            raw_host_arch(&prog, t)
        };
        v.insert("DEB_TARGET_ARCH".into(), Some(a.clone()));
        if needs(TARGET_ARCH_TUPLE) {
            let tp = debarch_to_debtuple(t, &a);
            for (k, i) in [
                ("DEB_TARGET_ARCH_ABI", 0usize),
                ("DEB_TARGET_ARCH_LIBC", 1),
                ("DEB_TARGET_ARCH_OS", 2),
                ("DEB_TARGET_ARCH_CPU", 3),
            ] {
                v.insert(k.into(), tp.get(i).cloned());
            }
        }
        if needs(TARGET_ARCH_ATTR) {
            let (bits, endian) = debarch_to_abiattrs(t, &a).unwrap_or((None, None));
            v.insert("DEB_TARGET_ARCH_BITS".into(), bits);
            v.insert("DEB_TARGET_ARCH_ENDIAN".into(), endian);
        }
        if needs(TARGET_MULTIARCH) {
            v.insert("DEB_TARGET_MULTIARCH".into(), debarch_to_multiarch(t, &a));
        }
        if needs(TARGET_GNU_TUPLE) {
            let gt = if perl_eq(&file, "req_target_gnu_type", &req_target_gnu_type, 343) {
                debarch_to_gnutriplet(t, &a)
            } else {
                Some(req_target_gnu_type.s().to_string())
            };
            v.insert("DEB_TARGET_GNU_TYPE".into(), gt.clone());
            let parts = match &gt {
                Some(s) => perl_split_dash(s, 2),
                None => {
                    uninit(&file, "v{\"DEB_TARGET_GNU_TYPE\"}", "split", 348);
                    Vec::new()
                }
            };
            v.insert("DEB_TARGET_GNU_CPU".into(), parts.first().cloned());
            v.insert("DEB_TARGET_GNU_SYSTEM".into(), parts.get(1).cloned());
        }
    }

    // ---- actions ----
    match action.as_str() {
        "list" => {
            let mut keys: Vec<&str> = ARCH_VAR_NAMES.to_vec();
            keys.sort_unstable();
            for k in keys {
                println!("{k}={}", vstr(&v, k, &file, 354));
            }
        }
        "print-set" => {
            let mut keys: Vec<&str> = ARCH_VAR_NAMES.to_vec();
            keys.sort_unstable();
            if print_format == "shell" {
                let mut out = String::new();
                for k in &keys {
                    out.push_str(&format!("{k}={}; ", vstr(&v, k, &file, 359)));
                }
                out.push_str("export ");
                out.push_str(&keys.join(" "));
                out.push('\n');
                print!("{out}");
            } else {
                for k in &keys {
                    println!("export {k} = {}", vstr(&v, k, &file, 364));
                }
            }
        }
        "print-unset" => {
            let mut keys: Vec<&str> = ARCH_VAR_NAMES.to_vec();
            keys.sort_unstable();
            if print_format == "shell" {
                println!("unset {}", keys.join(" "));
            } else {
                for k in &keys {
                    println!("undefine {k}");
                }
            }
        }
        "equal" => {
            let host = v.get("DEB_HOST_ARCH").and_then(|x| x.clone());
            let eq = debarch_eq_t(t, host.as_deref(), req_eq_arch.opt());
            return if eq { 0 } else { 1 };
        }
        "is" => {
            let host = v.get("DEB_HOST_ARCH").and_then(|x| x.clone());
            let m = debarch_is_t(t, host.as_deref(), req_is_arch.opt());
            return if m { 0 } else { 1 };
        }
        "command" => {
            // @ENV{keys %v} = values %v; exec @ARGV or syserr
            //
            // perl exec semantics: a single scalar argument containing
            // shell metacharacters is run via the shell; otherwise it is
            // split on perl `split ' '` whitespace and execvp'd. Multiple
            // arguments always execvp directly.
            let mut c = if command_args.is_empty() {
                syserr(&prog, "unable to execute ", "No such file or directory");
            } else if command_args.len() == 1 {
                let arg = &command_args[0];
                if arg.bytes().any(is_shell_meta) {
                    let mut cc = std::process::Command::new("sh");
                    cc.arg("-c").arg(arg);
                    cc
                } else {
                    // perl `split ' '`: [\t\n\v\f\r ]+ runs, edges skipped.
                    let fields: Vec<&str> = arg
                        .split([' ', '\t', '\x0b', '\x0c', '\r'])
                        .filter(|s| !s.is_empty())
                        .collect();
                    match fields.split_first() {
                        Some((f0, rest)) => {
                            let mut cc = std::process::Command::new(*f0);
                            cc.args(rest);
                            cc
                        }
                        // exec fails without a syscall — perl $! stays
                        // unset, so syserr prints an empty errno string.
                        None => {
                            syserr(&prog, &format!("unable to execute {arg}"), "");
                        }
                    }
                }
            } else {
                let mut cc = std::process::Command::new(&command_args[0]);
                cc.args(&command_args[1..]);
                cc
            };
            for (k, val) in &v {
                // perl's tied %ENV stores undef as the empty string,
                // not a deletion.
                c.env(k, val.as_deref().unwrap_or(""));
            }
            match c.status() {
                Ok(st) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::process::ExitStatusExt;
                        if let Some(sig) = st.signal() {
                            return 128 + sig;
                        }
                    }
                    return st.code().unwrap_or(1);
                }
                Err(_) => {
                    let joined = command_args.join(" ");
                    syserr(
                        &prog,
                        &format!("unable to execute {joined}"),
                        "No such file or directory",
                    );
                }
            }
        }
        "query" => {
            let k = req_variable_to_print.clone().unwrap();
            // print "$v{$req_variable_to_print}\n" — undef warns line 385
            match v.get(&k) {
                Some(Some(s)) => println!("{s}"),
                Some(None) => {
                    uninit(
                        &file,
                        &format!("v{{\"{k}\"}}"),
                        "concatenation (.) or string",
                        385,
                    );
                    println!();
                }
                None => println!(),
            }
        }
        "list-known" => {
            for arch in valid_arches(t) {
                let (bits, endian) = debarch_to_abiattrs(t, &arch).unwrap_or((None, None));
                // next if $req_match_endian and $endian ne $req_match_endian;
                if req_match_endian.truthy() {
                    let ne = match &endian {
                        Some(e) => e != req_match_endian.s(),
                        None => {
                            uninit(&file, "endian", "string ne", 390);
                            true
                        }
                    };
                    if ne {
                        continue;
                    }
                }
                // next if $req_match_bits and $bits ne $req_match_bits;
                if req_match_bits.truthy() {
                    let ne = match &bits {
                        Some(b) => b != req_match_bits.s(),
                        None => {
                            uninit(&file, "bits", "string ne", 391);
                            true
                        }
                    };
                    if ne {
                        continue;
                    }
                }
                // next if $req_match_wildcard and not debarch_is($arch, $req_match_wildcard);
                if req_match_wildcard.truthy()
                    && !debarch_is_t(t, Some(&arch), req_match_wildcard.opt())
                {
                    continue;
                }
                println!("{arch}");
            }
        }
        _ => unreachable!(),
    }
    0
}
