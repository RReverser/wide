//! Finds the public functions of the SIMD types and compiles a crate with an
//! `extern "C"` function for each of them.
//!
//! The assembly of `wide` itself wouldn't show what the functions cost in a
//! user's code: they are small and normally inlined, and some targets pass
//! vectors by reference in functions with the Rust ABI.

use crate::Config;
use serde_json::Value;
use std::{fmt::Write, fs, path::Path, process::Command};

/// The traits whose functions are included.
const TRAITS: [&str; 13] = [
    "Neg", "Not", "Add", "Sub", "Mul", "Div", "Rem", "BitAnd", "BitOr", "BitXor", "Shl", "Shr",
    "From",
];

pub struct Function {
    /// The path of the function, such as `u8x16::add` or
    /// `<u8x16 as Shl<u32>>::shl`.
    pub path: String,
    inputs: Vec<String>,
    output: String,
}

fn cargo(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO"));
    command
        .current_dir(root)
        // Allows unstable options with a stable compiler
        .env("RUSTC_BOOTSTRAP", "1")
        .env("CARGO_TARGET_DIR", root.join("target"));
    command
}

/// Lists the functions with the help of `rustdoc`.
pub fn public_functions(root: &Path) -> Vec<Function> {
    let status = cargo(root)
        .args(["rustdoc", "--lib", "--", "-Zunstable-options"])
        .arg("--output-format=json")
        .status()
        .unwrap();
    assert!(status.success());
    let docs = fs::read_to_string(root.join("target/doc/wide.json")).unwrap();
    let docs: Value = serde_json::from_str(&docs).unwrap();
    let items = docs["index"].as_object().unwrap();

    let mut functions = Vec::new();
    for item in items.values() {
        let block = &item["inner"]["impl"];
        let Some(self_type) = type_name(&block["for"], "").filter(|name| bytes(name).is_some())
        else {
            continue;
        };
        let implementer = match block["trait"]["path"].as_str() {
            None => self_type.clone(),
            Some(path) if TRAITS.contains(&path) => {
                let operand = &block["trait"]["args"]["angle_bracketed"]["args"][0]["type"];
                if operand.is_null() {
                    self_type.clone()
                } else if let Some(operand) = type_name(operand, "")
                    // The others only convert the operand and then call these
                    && (bytes(&operand).is_some() || path.starts_with("Sh") && operand == "u32")
                {
                    format!("<{self_type} as {path}<{operand}>>")
                } else {
                    continue;
                }
            }
            Some(_) => continue,
        };
        for id in block["items"].as_array().unwrap() {
            let function = &items[&id.to_string()];
            functions.extend(wrapper(function, &self_type, &implementer));
        }
    }
    functions
}

/// Returns `None` for items that aren't functions and for functions that are
/// deprecated or take references.
fn wrapper(item: &Value, self_type: &str, implementer: &str) -> Option<Function> {
    let function = item["inner"].get("function")?;
    let generics = match function["generics"]["params"].as_array()?.as_slice() {
        [] => "",
        // `extract_const` and `replace_const`
        [param] if param["name"] == "INDEX" => "::<1>",
        // `select` and comparisons, which use the same type for everything
        [param] if !param["kind"]["type"].is_null() => "",
        _ => return None,
    };
    if !item["deprecation"].is_null() {
        return None;
    }
    let signature = &function["sig"];
    let type_name = |ty| type_name(ty, self_type);
    Some(Function {
        path: format!("{implementer}::{}{generics}", item["name"].as_str()?),
        inputs: signature["inputs"]
            .as_array()?
            .iter()
            .map(|input| type_name(&input[1]))
            .collect::<Option<_>>()?,
        output: match &signature["output"] {
            Value::Null => return None,
            output => type_name(output)?,
        },
    })
}

/// Returns the source code of a type, or `None` if it isn't supported.
fn type_name(ty: &Value, self_type: &str) -> Option<String> {
    let (kind, ty) = ty.as_object()?.iter().next()?;
    match kind.as_str() {
        // Generic parameters and the outputs of operators are all `Self` here
        "generic" | "qualified_path" => Some(self_type.into()),
        "primitive" => Some(ty.as_str()?.into()),
        // Macros can add `crate::`
        "resolved_path" => Some(ty["path"].as_str()?.rsplit("::").next()?.into()),
        "array" => Some(format!(
            "[{}; {}]",
            type_name(&ty["type"], self_type)?,
            ty["len"].as_str()?
        )),
        "tuple" => {
            let types = ty.as_array()?.iter().map(|ty| type_name(ty, self_type));
            Some(format!(
                "({})",
                types.collect::<Option<Vec<_>>>()?.join(", ")
            ))
        }
        _ => None,
    }
}

/// Returns the size of a SIMD type.
fn bytes(ty: &str) -> Option<usize> {
    let (bits, lanes) = ty.strip_prefix(['i', 'u', 'f'])?.split_once('x')?;
    Some(bits.parse::<usize>().ok()? * lanes.parse::<usize>().ok()? / 8)
}

/// Compiles the functions to assembly, or to a module for Wasm. Each is named
/// `mca_` and its index.
pub fn compile(root: &Path, functions: &[Function], config: &Config, output: &Path) {
    let is_wasm = config.is_wasm();
    let mut source = String::from(
        "#![allow(improper_ctypes_definitions, unused_imports)]
use core::{mem::transmute, ops::*};
use wide::*;
",
    );
    for (index, function) in functions.iter().enumerate() {
        let mut parameters = String::new();
        let mut arguments = String::new();
        for (index, ty) in function.inputs.iter().enumerate() {
            match bytes(ty) {
                // These would be passed in memory, from which LLVM would load
                // single lanes. Takes them in several registers instead.
                Some(bytes) if bytes > config.vector_bytes => {
                    let parts: Vec<_> = (0..bytes / config.vector_bytes)
                        .map(|part| format!("x{index}_{part}"))
                        .collect();
                    for part in &parts {
                        write!(parameters, "{part}: u8x{}, ", config.vector_bytes).unwrap();
                    }
                    let parts = parts.join(", ");
                    write!(arguments, "unsafe {{ transmute::<_, {ty}>([{parts}]) }}, ").unwrap();
                }
                _ => {
                    write!(parameters, "x{index}: {ty}, ").unwrap();
                    write!(arguments, "x{index}, ").unwrap();
                }
            }
        }
        let Function { path, output, .. } = function;
        writeln!(
            source,
            "#[unsafe(no_mangle)]
pub extern \"C\" fn mca_{index}({parameters}) -> {output} {{ {path}({arguments}) }}"
        )
        .unwrap();
    }

    let package = root.join("target/mca-wrappers");
    fs::create_dir_all(&package).unwrap();
    fs::write(package.join("lib.rs"), source).unwrap();
    fs::write(
        package.join("Cargo.toml"),
        "[package]
name = \"mca-wrappers\"
edition = \"2024\"

[lib]
path = \"lib.rs\"

[dependencies]
wide = { path = \"../..\" }

[workspace]
",
    )
    .unwrap();

    let (crate_type, emit) = if is_wasm {
        ("cdylib", "link")
    } else {
        ("lib", "asm")
    };
    // These apply to `wide` too, not only to the wrappers. The locations of
    // panics would change with every edit, and calls would hide the code of
    // large functions.
    let flags = format!(
        "{} -Zlocation-detail=none -Cllvm-args=-inline-threshold=100000",
        config.flags
    );
    let status = cargo(root)
        .current_dir(package)
        .env("RUSTFLAGS", flags)
        .args(["rustc", "--release", "--lib", "--target", config.target])
        .args(["--crate-type", crate_type, "--"])
        .arg(format!("--emit={emit}={}", output.display()))
        // Otherwise equal functions become jumps to one of them
        .args(["-Zmerge-functions=disabled", "-Ccodegen-units=1"])
        .status()
        .unwrap();
    assert!(status.success());
}
