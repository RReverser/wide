# Cycles of every function

The files here list how many cycles each public function of the SIMD types takes
according to
[`llvm-mca`](https://llvm.org/docs/CommandGuide/llvm-mca.html). They are
committed so that the diff of a pull request shows which functions it makes
faster or slower. CI fails when they are out of date.

There is a file for each target and instruction set, with a line for each
function:

```
u8x16::add: 0.33
<u8x16 as Shl<u32>>::shl: 1.33
```

The cycles are how many each call takes when there are many independent ones,
such as in a loop over an array. CPUs run several instructions at once, so it
can be less than 1. This is the "Block RThroughput" that `llvm-mca` prints.
Loads, stores and the setup of stack frames are left out, since inlined functions
keep their inputs, constants and results in registers and have no frame of their
own.

`llvm-mca` can't follow jumps, so it only gets the main path through each
function: the one where no condition jumps. Compilers move panics and other cold
branches out of that path. If it has a loop or a call, the function has `loop` or
`call` instead of a number.

The cycles don't include latency: how long an instruction waits for the result
of an earlier one.

## CPUs

Each x86 instruction set is measured on the newest CPU that supports it, but no
later one, and that LLVM has data for:

| Instruction set | CPU                   | Name in LLVM     |
| --------------- | --------------------- | ---------------- |
| SSE2            | Any x86-64            | `x86-64`         |
| SSSE3           | Intel Atom (Bonnell)  | `bonnell`        |
| SSE4.1          | Intel Penryn          | `penryn`         |
| SSE4.2          | Intel Silvermont      | `silvermont`     |
| AVX             | AMD Jaguar            | `btver2`         |
| AVX2            | Intel Panther Lake    | `pantherlake`    |
| AVX-512         | Intel Sapphire Rapids | `sapphirerapids` |

LLVM has no data for CPUs with only SSE2 or SSE4.1, and uses that of Intel Sandy
Bridge for them. For Panther Lake it uses the data of Alder Lake.

AArch64 is measured on the Apple M1 (`apple-m1`), since the tests on CI run on
Macs. LLVM has the same data for all CPUs by Apple, which was made for one of
the first.

Different files are for different CPUs, so their cycles can't be compared with
each other, only with an earlier version of the same file.

The `wasm32` files have the cycles of the native code that Wasmtime compiles the
functions to: `-x86_64` for Sapphire Rapids, and `-aarch64` for the Apple M1.
There are none for `wasm64`, which uses the same SIMD code.

## Functions

Functions with generic parameters use the same type for all of them, or index 1.
`shuffle_consts` and functions that take or return references are missing.

## Updating

Run this and commit the changes:

```bash
cargo +1.101.0 run -p mca
```

It can also update only some files, such as those that start with `x86_64` or
`wasm32-simd128`:

```bash
cargo +1.101.0 run -p mca -- x86_64 wasm32-simd128
```

It needs these versions, since others can generate different code:

- Rust 1.101.0 with the targets `x86_64-unknown-linux-gnu`,
  `i686-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` and
  `wasm32-unknown-unknown`
- `llvm-mca` from LLVM 23, in `PATH` or in the environment variable `LLVM_MCA`
- Wasmtime 52.0.1, in `PATH` or in the environment variable `WASMTIME`
