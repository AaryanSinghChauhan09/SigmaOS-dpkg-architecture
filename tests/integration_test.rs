use sigmaos_dpkg_architecture::{
    arch_is_concerned, arch_to_gnutriplet, arch_to_multiarch, gnu_to_multiarch,
};
use std::process::Command;

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_dpkg-architecture"))
}

#[test]
fn list_emits_full_variable_family() {
    let out = bin().arg("-a").arg("arm64").arg("-l").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("DEB_HOST_ARCH=arm64\n"));
    assert!(text.contains("DEB_HOST_GNU_TYPE=aarch64-linux-gnu\n"));
    assert!(text.contains("DEB_HOST_MULTIARCH=aarch64-linux-gnu\n"));
    assert!(text.contains("DEB_HOST_ARCH_BITS=64\n"));
    assert!(text.contains("DEB_TARGET_ARCH=arm64\n")); // target defaults to host
    assert!(text.contains("DEB_BUILD_ARCH=amd64\n") || text.contains("DEB_BUILD_ARCH="));
}

#[test]
fn query_equal_is_and_list_known() {
    assert!(
        bin()
            .arg("-a")
            .arg("armhf")
            .arg("-q")
            .arg("DEB_HOST_GNU_TYPE")
            .output()
            .unwrap()
            .stdout
            == b"arm-linux-gnueabihf\n"
    );
    let e = bin()
        .arg("-a")
        .arg("arm64")
        .arg("-e")
        .arg("arm64")
        .output()
        .unwrap();
    assert!(e.status.success() && e.stdout.is_empty()); // real tool is silent
    assert!(!bin()
        .arg("-a")
        .arg("arm64")
        .arg("-e")
        .arg("amd64")
        .output()
        .unwrap()
        .status
        .success());
    // wildcard forms
    for (pat, want) in [
        ("any", true),
        ("linux-any", true),
        ("linux-amd64", true),
        ("any-amd64", true),
        ("amd64", true),
        ("arm*", false),
        ("amd6?", false),
        ("kfreebsd-any", false),
    ] {
        let s = bin()
            .arg("-a")
            .arg("amd64")
            .arg("-i")
            .arg(pat)
            .output()
            .unwrap();
        assert_eq!(s.status.success(), want, "pattern {}", pat);
    }
    let l = bin().arg("-L").output().unwrap();
    let n = String::from_utf8_lossy(&l.stdout).lines().count();
    assert!(n > 200, "known arches: {}", n);
    let w = bin().arg("-W").arg("linux-any").arg("-L").output().unwrap();
    assert!(String::from_utf8_lossy(&w.stdout).lines().count() < n);
    // hyphenated arch names: wildcard arch part may itself contain '-'
    let w2 = bin()
        .arg("-W")
        .arg("any-musl-linux-amd64")
        .arg("-L")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&w2.stdout)
            .lines()
            .collect::<Vec<_>>(),
        vec!["musl-linux-amd64"]
    );
}

#[test]
fn print_set_unset_formats() {
    let s = bin().arg("-a").arg("i386").arg("-s").output().unwrap();
    let text = String::from_utf8_lossy(&s.stdout);
    assert!(text.contains("DEB_HOST_ARCH=i386;"));
    assert!(text.contains("; export DEB_BUILD_ARCH "));
    assert!(text.contains(" DEB_HOST_ARCH "));
    let m = bin()
        .arg("-a")
        .arg("i386")
        .arg("-s")
        .arg("--print-format")
        .arg("make")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&m.stdout).contains("export DEB_HOST_ARCH = i386"));
    let u = bin().arg("-u").output().unwrap();
    assert!(String::from_utf8_lossy(&u.stdout).starts_with("unset DEB_"));
}

#[test]
fn host_type_resolves_arch() {
    let out = bin()
        .arg("-t")
        .arg("arm-linux-gnueabihf")
        .arg("-q")
        .arg("DEB_HOST_ARCH")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "armhf");
    let bad = bin()
        .arg("-a")
        .arg("nosucharch")
        .arg("-l")
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

#[test]
fn public_architecture_helpers_share_the_tool_tables() {
    assert_eq!(
        arch_to_gnutriplet("amd64").as_deref(),
        Some("x86_64-linux-gnu")
    );
    assert_eq!(
        arch_to_multiarch("arm64").as_deref(),
        Some("aarch64-linux-gnu")
    );
    assert_eq!(
        gnu_to_multiarch("x86_64-linux-gnu").as_deref(),
        Some("x86_64-linux-gnu")
    );
}

#[test]
fn architecture_concern_rules_apply_negative_patterns() {
    assert!(arch_is_concerned("amd64", &["!arm64".into()]));
    assert!(!arch_is_concerned("arm64", &["!arm64".into()]));
    assert!(arch_is_concerned(
        "arm64",
        &["!amd64".into(), "arm64".into()]
    ));
}
