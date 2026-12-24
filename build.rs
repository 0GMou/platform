//! Puts the files of the interface and of the brand inside the program.

use std::fmt::Write;
use std::path::Path;
use std::{env, fs};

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
