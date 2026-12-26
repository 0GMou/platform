//! Puts the files of the interface and of the brand inside the program, the one that goes inside the
//! machines, and what Windows shows of it.

use std::fmt::Write;
use std::path::Path;
use std::process::Command;
use std::{env, fs};

use serde_json::Value;
use winresource::WindowsResource;

/// Where the program for the machines is.
const GUEST: &str = "crates/guest";
/// The machines that can have it, with the name that the application gives to the one of each.
const LINUX: [(&str, &str); 2] = [
    ("x86_64-unknown-linux-musl", "guest-linux-x86-64"),
    ("aarch64-unknown-linux-musl", "guest-linux-arm64"),
];
/// With the tools that Rust brings, whatever computer this is.
const FOR_LINUX: &str = "-Clinker=rust-lld -Clinker-flavor=ld.lld -Clink-self-contained=yes";
/// Without the libraries of whoever makes it, which the machine does not have.
const FOR_WINDOWS: &str = "-Ctarget-feature=+crt-static";
const FOLDERS: [&str; 2] = ["brand", "web"];

fn main() {
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    let mut list = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for folder in FOLDERS {
        println!("cargo::rerun-if-changed={folder}");
        add(&Path::new(&root).join(folder), folder, &mut list);
    }
    list.push_str("];\n");
    let target = Path::new(&env::var("OUT_DIR").unwrap()).join("embedded.rs");
    fs::write(target, list).unwrap();
    make_guest();
    if env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows") {
        describe();
    }
}

/// Makes the program that goes inside the machines, for each kind of them.
fn make_guest() {
    for path in [GUEST, "Cargo.toml", "Cargo.lock", "rust-toolchain.toml"] {
        println!("cargo::rerun-if-changed={path}");
    }
    let windows = match env::var("HOST").unwrap().ends_with("windows-msvc") {
        true => "x86_64-pc-windows-msvc",
        false => "x86_64-pc-windows-gnu",
    };
    let place = env::var("OUT_DIR").unwrap();
    let place = Path::new(&place);
    let folder = place.join("guest");
    let mut command = Command::new(env::var("CARGO").unwrap());
    command
        .args([
            "build",
            "--locked",
            "--quiet",
            "--package",
            "guest",
            "--bin",
            "guest",
        ])
        .args(["--profile", "guest", "--target-dir"])
        .arg(&folder);
    // What is asked for the application is not for this one.
    for name in [
        "CARGO_ENCODED_RUSTFLAGS",
        "RUSTFLAGS",
        "RUSTC_WORKSPACE_WRAPPER",
        "CARGO_BUILD_TARGET",
    ] {
        command.env_remove(name);
    }
    let linux = LINUX.map(|(target, name)| (target, name, FOR_LINUX, ""));
    let windows = (windows, "guest-windows-x86-64", FOR_WINDOWS, ".exe");
    let all = [&linux[..], &[windows]].concat();
    for (target, _, flags, _) in &all {
        let name = target.to_uppercase().replace('-', "_");
        command.args(["--target", target]);
        command.env(format!("CARGO_TARGET_{name}_RUSTFLAGS"), flags);
    }
    assert!(
        command.status().is_ok_and(|ended| ended.success()),
        "the program that goes inside the machines cannot be made. Outside Windows, the one for \
         Windows needs MinGW-w64, which in Debian and Ubuntu is gcc-mingw-w64-x86-64"
    );
    for (target, name, _, ending) in &all {
        let made = folder.join(format!("{target}/guest/guest{ending}"));
        fs::copy(made, place.join(name)).unwrap();
    }
}

/// The icon, and the name and version that Windows says when it asks for a permission.
fn describe() {
    let brand: Value = serde_json::from_slice(&fs::read("brand/brand.json").unwrap()).unwrap();
    let name = brand["name"].as_str().unwrap();
    WindowsResource::new()
        .set_icon("brand/logo.ico")
        .set("ProductName", name)
        .set("FileDescription", name)
        // The installer reads it from here.
        .set("InternalName", brand["identifier"].as_str().unwrap())
        .compile()
        .unwrap();
}

fn add(folder: &Path, prefix: &str, list: &mut String) {
    let mut entries: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let name = format!("{prefix}/{}", path.file_name().unwrap().to_str().unwrap());
        if path.is_dir() {
            add(&path, &name, list);
        } else {
            writeln!(list, "    ({name:?}, include_bytes!({path:?})),").unwrap();
        }
    }
}
