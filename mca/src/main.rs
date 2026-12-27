//! Writes how many cycles `wide`'s public functions take, as estimated by
//! `llvm-mca`. See `mca/README.md`.

mod wrappers;

use serde_json::Value;
use std::{
    env, fs,
    io::Write as _,
    path::Path,
    process::{Command, Stdio},
    thread,
};

/// A target and its features, which have their own code in `wide`.
struct Config {
    /// The name of the file with the results.
    name: &'static str,
    target: &'static str,
    /// Wasm uses the newest CPUs of both architectures instead.
    cpu: &'static str,
    /// The size of the largest vector registers.
    vector_bytes: usize,
    flags: &'static str,
}

impl Config {
    fn is_wasm(&self) -> bool {
        self.target.starts_with("wasm")
    }
}

const I686: &str = "i686-unknown-linux-gnu";
const X86_64: &str = "x86_64-unknown-linux-gnu";
const AARCH64: &str = "aarch64-unknown-linux-gnu";
const WASM32: &str = "wasm32-unknown-unknown";

// For each instruction set, the newest CPU that supports it, but no later one,
// and that LLVM has data for.

/// LLVM has no data for CPUs with only SSE2 or SSE4.1, and uses that of Sandy
/// Bridge for them.
const SSE2: &str = "x86-64";
const SSSE3: &str = "bonnell";
const SSE4_1: &str = "penryn";
const SSE4_2: &str = "silvermont";
const AVX: &str = "btver2";
/// LLVM uses the data of Alder Lake for it. The data of `lunarlake` is wrong:
/// it has most instructions occupy a port for their whole latency.
const AVX2: &str = "pantherlake";
const AVX512: &str = "sapphirerapids";
/// The tests on CI run on Macs, and this is the default CPU for their target.
/// LLVM has the same data for all CPUs by Apple.
const NEON: &str = "apple-m1";

const fn config(
    name: &'static str,
    target: &'static str,
    cpu: &'static str,
    vector_bytes: usize,
    flags: &'static str,
) -> Config {
    Config {
        name,
        target,
        cpu,
        vector_bytes,
        flags,
    }
}

/// The same configurations as in the tests on CI, where AVX2 and AVX-512 are the
/// native features, and AVX, which `wide` also has code for. wasm64 is missing
/// because it uses the same SIMD code as wasm32.
///
/// Wasm has no jump tables because Wasmtime would show them as instructions,
/// and i686 is static because it would need calls to find constants otherwise.
#[rustfmt::skip]
const CONFIGS: [Config; 13] = [
    config("i686-sse2", I686, SSE2, 16, "-Crelocation-model=static"),
    config("i686-avx2", I686, AVX2, 32, "-Crelocation-model=static -Ctarget-cpu=x86-64-v3"),
    config("x86_64-sse2", X86_64, SSE2, 16, ""),
    config("x86_64-ssse3", X86_64, SSSE3, 16, "-Ctarget-feature=+ssse3"),
    config("x86_64-sse4.1", X86_64, SSE4_1, 16, "-Ctarget-feature=+sse4.1"),
    config("x86_64-sse4.2", X86_64, SSE4_2, 16, "-Ctarget-feature=+sse4.2"),
    config("x86_64-avx", X86_64, AVX, 32, "-Ctarget-feature=+avx"),
    config("x86_64-avx2", X86_64, AVX2, 32, "-Ctarget-cpu=x86-64-v3"),
    config("x86_64-avx512", X86_64, AVX512, 64, "-Ctarget-cpu=sapphirerapids"),
    config("aarch64-neon", AARCH64, NEON, 16, "-Ctarget-cpu=apple-m1"),
    config("wasm32-scalar", WASM32, AVX512, 16, "-Cjump-tables=no"),
    config("wasm32-simd128", WASM32, AVX512, 16, "-Cjump-tables=no -Ctarget-feature=+simd128"),
    config("wasm32-relaxed", WASM32, AVX512, 16, "-Cjump-tables=no -Ctarget-feature=+simd128,+relaxed-simd"),
];

/// The assembly or cycles of the function that has this index in the output of
/// `wrappers::public_functions`.
type Indexed = (usize, String);

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let functions = wrappers::public_functions(root);
    let write = |name: &str, cycles| {
        write_cycles(&root.join(format!("mca/{name}.txt")), &functions, cycles)
    };

    // The arguments are the names of configurations or how they start
    let filters: Vec<_> = env::args().skip(1).collect();
    let write = &write;
    thread::scope(|scope| {
        for config in CONFIGS {
            let name = config.name;
            if !filters.is_empty() && !filters.iter().any(|filter| name.starts_with(filter)) {
                continue;
            }
            let output = root.join(format!("target/mca-{name}"));
            wrappers::compile(root, &functions, &config, &output);
            if config.is_wasm() {
                for (arch, target, cpu) in [("x86_64", X86_64, AVX512), ("aarch64", AARCH64, NEON)]
                {
                    let wasm = output.clone();
                    scope.spawn(move || {
                        let assembly = wasmtime_assembly(&wasm, target);
                        write(&format!("{name}-{arch}"), estimate(assembly, target, cpu));
                    });
                }
            } else {
                scope.spawn(move || {
                    let assembly = rustc_assembly(&output);
                    write(name, estimate(assembly, config.target, config.cpu));
                });
            }
        }
    });
}

/// Writes a line for each function.
fn write_cycles(path: &Path, functions: &[wrappers::Function], cycles: Vec<Indexed>) {
    assert_eq!(cycles.len(), functions.len());
    let mut lines: Vec<_> = cycles
        .iter()
        .map(|(index, cycles)| (&functions[*index].path, cycles))
        .collect();
    // Keeps the functions of a type together
    lines.sort_by_key(|(path, _)| path.trim_start_matches('<'));
    let lines = lines
        .iter()
        .map(|(path, cycles)| format!("{path}: {cycles}\n"));
    fs::write(path, lines.collect::<String>()).unwrap();
}

/// Returns the program to run for a tool, which an environment variable such as
/// `LLVM_MCA` can override.
fn tool(name: &str) -> Command {
    let variable = name.to_uppercase().replace('-', "_");
    Command::new(env::var(variable).unwrap_or(name.into()))
}

/// Runs a command with the given input and returns what it prints.
fn run(command: &mut Command, input: String) -> String {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // `llvm-mca` has thousands of warnings, so this is only for errors
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    let mut stdin = child.stdin.take().unwrap();
    let writer = thread::spawn(move || stdin.write_all(input.as_bytes()));
    let output = child.wait_with_output().unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{command:?}: {errors}");
    writer.join().unwrap().unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// Returns how many cycles each function takes when there are many calls.
fn estimate(functions: Vec<Indexed>, target: &str, cpu: &str) -> Vec<Indexed> {
    let paths = functions
        .iter()
        .map(|(index, body)| (*index, main_path(body)));
    let paths: Vec<_> = paths.collect();
    let code = paths.iter().filter_map(|(index, path)| {
        let path = path.as_ref().ok()?.join("\n");
        Some(format!(
            "# LLVM-MCA-BEGIN {index}\n{path}\n# LLVM-MCA-END\n"
        ))
    });
    let mut llvm_mca = tool("llvm-mca");
    llvm_mca.args(["--mtriple", target, "--mcpu", cpu, "--json"]);
    llvm_mca.args(["--resource-pressure=false", "--instruction-info=false"]);
    // The throughput is calculated and doesn't depend on the simulation
    llvm_mca.arg("--iterations=1");
    // Wasmtime's assembly has addresses that are too far away
    llvm_mca.arg("--skip-unsupported-instructions=parse-failure");
    let report: Value = serde_json::from_str(&run(&mut llvm_mca, code.collect())).unwrap();

    let regions = report["CodeRegions"].as_array().unwrap();
    let cycles = |index: usize| {
        let region = regions
            .iter()
            .find(|region| region["Name"] == index.to_string());
        // Regions without instructions are missing
        let Some(summary) = region.map(|region| &region["SummaryView"]) else {
            return 0.0;
        };
        summary["BlockRThroughput"].as_f64().unwrap()
    };
    let cycles = paths.iter().map(|(index, path)| {
        let cycles = match path {
            Ok(_) => format!("{:.2}", cycles(*index)),
            Err(reason) => (*reason).into(),
        };
        (*index, cycles)
    });
    cycles.collect()
}

/// Returns the instructions to measure on the main path through a function,
/// since `llvm-mca` doesn't follow jumps. That is the path where no condition
/// jumps, because compilers move panics and other unlikely code out of the way.
///
/// Fails with `loop` or `call` if the path has one of these.
fn main_path(body: &str) -> Result<Vec<&str>, &'static str> {
    let lines: Vec<_> = body.lines().map(split_label).collect();
    let mut path = Vec::new();
    let mut labels = Vec::new();
    let mut position = 0;
    while let Some(&(label, instruction)) = lines.get(position) {
        position += 1;
        if !label.is_empty() {
            labels.push(label);
        }
        let mut words = instruction.split_whitespace();
        let name = words.next().unwrap_or("");
        let target = words.last().unwrap_or("");
        let target = target.trim_start_matches('#').trim_start_matches("0x");
        let is_jump = ["j", "b.", "cbz", "cbnz", "tbz", "tbnz"]
            .iter()
            .any(|start| name.starts_with(start));
        match name {
            "ret" | "retq" | "retl" => break,
            "bl" | "blr" | "call" | "callq" | "calll" | "ud2" | "brk" | "udf" => {
                return Err("call");
            }
            _ if labels.contains(&target) => return Err("loop"),
            "jmp" | "b" | "br" => {
                // Labels that are missing belong to other functions
                let target = lines.iter().position(|(label, _)| *label == target);
                position = target.ok_or("call")?;
            }
            _ if !is_jump && is_measured(instruction) => path.push(instruction),
            _ => {}
        }
    }
    Ok(path)
}

/// Splits a line into its label, which can be empty, and its instruction.
fn split_label(line: &str) -> (&str, &str) {
    let line = line.trim();
    match line.split_once(':') {
        Some((label, rest)) if !label.contains(char::is_whitespace) => (label, rest.trim()),
        _ => ("", line),
    }
}

/// Returns whether a line has an instruction to measure. Loads and stores are
/// left out, because inlined functions keep inputs, constants and results in
/// registers. They have no stack frame of their own either.
fn is_measured(line: &str) -> bool {
    let name = line.split_whitespace().next().unwrap_or("");
    let is_stack_frame = name.starts_with("push")
        || name.starts_with("pop") && !name.starts_with("popcnt")
        || line
            .split([' ', '\t', ','])
            .any(|operand| ["sp", "%esp", "%rsp"].contains(&operand));
    let is_x86_move = name.contains("mov") && !name.contains("pmov") && line.contains('(');
    let is_aarch64_move = ["ldr", "ldp", "ldu", "str", "stp", "stu"]
        .iter()
        .any(|start| name.starts_with(start));
    let is_instruction = line.starts_with(|c: char| c.is_ascii_lowercase());
    is_instruction && !is_stack_frame && !is_x86_move && !is_aarch64_move
}

/// Returns the functions from the assembly that `rustc` wrote.
fn rustc_assembly(path: &Path) -> Vec<Indexed> {
    let assembly = fs::read_to_string(path).unwrap();
    let functions = assembly.split("\nmca_").skip(1).map(|function| {
        let (index, body) = function.split_once(':').unwrap();
        let (body, _) = body.split_once(".Lfunc_end").unwrap();
        (index.parse().unwrap(), body.into())
    });
    functions.collect()
}

/// Compiles a Wasm module with Wasmtime and returns the assembly of its
/// functions.
fn wasmtime_assembly(path: &Path, target: &str) -> Vec<Indexed> {
    let compiled = format!("{}-{target}", path.display());
    let mut compile = tool("wasmtime");
    compile.args(["compile", "--target", target, "-Oopt-level=2", "-o"]);
    compile.arg(&compiled).arg(path);
    if target == X86_64 {
        // There are no such presets for AArch64
        compile.arg("-Ccranelift-sapphirerapids");
    }
    run(&mut compile, String::new());
    let assembly = run(
        tool("wasmtime")
            .args(["objdump", "--addresses", "--traps=false", "--color=never"])
            .arg(compiled),
        String::new(),
    );
    let functions = assembly.split("]::mca_").skip(1).map(|function| {
        let (index, body) = function.split_once(':').unwrap();
        (index.parse().unwrap(), body.into())
    });
    functions.collect()
}
