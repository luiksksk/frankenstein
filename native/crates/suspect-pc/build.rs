//! The texts of the F1 menu: Darner's own in every language it has (`locales/*.json`), as a table in the program.
mod build_pictures;
#[path = "../suspect-core/json.rs"]
mod json;

use std::fmt::Write;
use std::path::Path;

/// `forward/nvngx.rs` as a library in `OUT_DIR`, which `render/neural_direct.rs` has in it. (As in Darner's build.)
fn forwarder() {
    println!("cargo:rerun-if-changed=forward/nvngx.rs");
    let var = |name: &str| std::env::var_os(name).expect("cargo sets it");
    // (A cross build names its linker to cargo, which hands it on.)
    let linker = std::env::var_os("RUSTC_LINKER").map(|path| {
        let mut arg = std::ffi::OsString::from("linker=");
        arg.push(path);
        ["-C".into(), arg]
    });
    let status = std::process::Command::new(var("RUSTC"))
        .args(["--crate-type", "cdylib", "--crate-name", "suspect_nvngx", "--edition", "2021"])
        .args(["-C", "opt-level=2", "-C", "panic=abort", "-C", "strip=symbols", "-C", "target-feature=+crt-static"])
        // (A debug record would name this machine's folders in the program.)
        .args(["-C", "link-arg=/DEBUG:NONE"])
        .arg("--target")
        .arg(var("TARGET"))
        .arg("-o")
        .arg(Path::new(&var("OUT_DIR")).join("suspect_nvngx.dll"))
        .arg("forward/nvngx.rs")
        .args(linker.into_iter().flatten())
        .status()
        .expect("rustc runs");
    assert!(status.success(), "forward/nvngx.rs did not compile");
}

/// `SUSPECT_NATIVE_NATIVE_USUAL=<file>`: the names of what runs usually draw with (`render/usual.rs`, whose tests make the file). Without it there are none.
fn usual() {
    println!("cargo:rerun-if-env-changed=SUSPECT_NATIVE_NATIVE_USUAL");
    let names = match std::env::var_os("SUSPECT_NATIVE_NATIVE_USUAL").filter(|file| !file.is_empty()) {
        Some(file) => {
            println!("cargo:rerun-if-changed={}", Path::new(&file).display());
            std::fs::read(&file).unwrap_or_else(|e| panic!("SUSPECT_NATIVE_NATIVE_USUAL: {}: {e}", Path::new(&file).display()))
        }
        None => Vec::new(),
    };
    assert!(names.len().is_multiple_of(16), "SUSPECT_NATIVE_NATIVE_USUAL is no list of names");
    std::fs::write(Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("usual.bin"), names).expect("writing usual.bin");
}

/// What is measured or reckoned for single cards (`perfis/placas.json`), as a table in the program. A file with a mistake ends the build.
fn cards() {
    println!("cargo:rerun-if-changed=../suspect-core/json.rs");
    let path = "../../../perfis/placas.json";
    println!("cargo:rerun-if-changed={path}");
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let cards = json::Parser::new(&text).parse_cards().unwrap_or_else(|e| panic!("{path}: {e}"));
    let mut table = "&[\n".to_owned();
    for json::Card { name, vram_gb, measured, note, settings } in cards {
        let settings: Vec<_> = settings.into_iter().collect();
        writeln!(table, "Card {{ name: {name:?}, vram_gb: {vram_gb:?}, measured: {measured}, note: {note:?}, settings: &{settings:?} }},").unwrap();
    }
    table.push_str("]\n");
    std::fs::write(Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("cards.rs"), table).expect("writing cards.rs");
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(suspect_profile_train)");
    println!("cargo:rerun-if-env-changed=SUSPECT_NATIVE_PROFILE_TRAIN");
    if std::env::var("SUSPECT_NATIVE_PROFILE_TRAIN").as_deref() == Ok("1") {
        println!("cargo:rustc-cfg=suspect_profile_train");
    }
    println!("cargo:rerun-if-changed=build.rs");
    build_pictures::write();
    forwarder();
    usual();
    cards();
    let dir = Path::new("../../../locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .collect();
    files.sort();
    for path in &files {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let locales: Vec<json::Locale> = files
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            json::Parser::new(&text)
                .parse_locale()
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        })
        .collect();
    let english = locales
        .iter()
        .position(|locale| locale.tag == "en")
        .expect("missing English catalog");
    let mut output = format!("const ENGLISH: usize = {english};\nconst CATALOGS: &[Catalog] = &[\n");
    for (i, locale) in locales.iter().enumerate() {
        let path = &files[i];
        assert!(
            !locale.tag.trim().is_empty() && !locale.name.trim().is_empty(),
            "{}: missing language tag or name",
            path.display()
        );
        assert!(
            !locales[..i].iter().any(|other| other.tag.eq_ignore_ascii_case(&locale.tag)),
            "{}: duplicate language tag {:?}",
            path.display(),
            locale.tag,
        );
        writeln!(
            output,
            "Catalog {{ tag: {:?}, name: {:?}, aliases: &{:?}, messages: &[",
            locale.tag, locale.name, locale.aliases
        )
        .unwrap();
        for (key, text) in &locale.messages {
            assert!(
                key.contains('.')
                    && key.split('.').all(|part| {
                        !part.is_empty()
                            && part
                                .bytes()
                                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                    }),
                "{}: invalid message key {key:?}",
                path.display(),
            );
            assert!(
                locales[english].messages.contains_key(key),
                "{}: message key {key:?} has no English text",
                path.display(),
            );
            writeln!(output, "({key:?}, {text:?}),").unwrap();
        }
        output.push_str("]},\n");
    }
    output.push_str("];\n");
    let out = std::env::var_os("OUT_DIR").unwrap();
    std::fs::write(Path::new(&out).join("locales.rs"), output).unwrap();
}
