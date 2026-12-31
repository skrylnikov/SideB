use std::{env, path::PathBuf, process::Command};

fn main() {
    let root = PathBuf::from("../ios/.build/xiph");
    let lib = root.join("arm64-macosx/libSideBOpus.a");
    if !lib.exists() {
        assert!(
            Command::new("bash")
                .arg("../ios/build-opus.sh")
                .status()
                .unwrap()
                .success()
        )
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let sources = [
        "src/DesktopAudio.swift",
        "../ios/SideB/ListeningStats.swift",
        "../ios/SideB/ListeningReport.swift",
        "../ios/SideB/PlaybackPlan.swift",
        "../ios/SideB/OpusStream.swift",
    ];
    for path in sources {
        println!("cargo:rerun-if-changed={path}")
    }
    println!("cargo:rerun-if-changed={}", lib.display());
    let smoke = env::var_os("CARGO_FEATURE_SMOKE").is_some();
    let module = if smoke {
        "SideBAudioSmoke"
    } else {
        "SideBAudio"
    };
    let name = format!("lib{module}.dylib");
    let status = Command::new("swiftc")
        .args([
            "-O",
            "-emit-library",
            "-module-name",
            module,
            "-D",
            "SIDEB_DESKTOP",
            "-target",
            "arm64-apple-macos14.0",
            "-module-cache-path",
        ])
        .arg(out.join("modules"))
        .arg("-I")
        .arg(root.join("include"))
        .arg("-import-objc-header")
        .arg(root.join("include/opusfile.h"))
        .args(sources)
        .arg(lib)
        .args([
            "-Xlinker",
            "-install_name",
            "-Xlinker",
            &format!("@rpath/{name}"),
            "-o",
        ])
        .arg(out.join(&name))
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::copy(
        out.join(&name),
        out.ancestors()
            .find(|p| p.ends_with("build"))
            .unwrap()
            .parent()
            .unwrap()
            .join(&name),
    )
    .unwrap();
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=dylib={module}");
    println!(
        "cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks,-rpath,@executable_path"
    );
}
