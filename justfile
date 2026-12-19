set windows-shell := ["bash", "-cu"]

# Show available recipes
[private]
default:
    @just --list

# Static checks CI runs
lint:
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    just feature-check
    cargo machete
    node tools/style/no-iife.mjs

# Format everything
fmt:
    cargo fmt --all

# Check each feature independently, without workspace feature unification
feature-check:
    cargo clippy -p fln --all-targets --no-default-features -- -D warnings
    for feature in macros uuid chrono serde; do cargo clippy -p fln --all-targets --no-default-features --features "$feature" -- -D warnings || exit $?; done

# Verify #![no_std] + alloc compatibility on lower crates
no-std:
    cargo clippy -p fln-literals --lib -- -D warnings
    cargo clippy -p fln-ast --lib --no-default-features -- -D warnings
    cargo clippy -p fln-ast --lib --no-default-features --features serde -- -D warnings

# Run all tests across the workspace
unit:
    cargo test --workspace --all-features

# Exercise minimal and independently enabled capabilities
feature-test:
    cargo test -p fln --no-default-features --lib --tests
    for feature in macros uuid chrono serde; do cargo test -p fln --no-default-features --features "$feature" --lib --tests || exit $?; done

# Build documentation with warnings as errors
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --all-features --no-deps

# Check WebAssembly target compatibility
wasm:
    cargo check -p fln-literals --target wasm32-unknown-unknown
    cargo check -p fln-literals --target wasm32-wasip2
    cargo check -p fln-ast --no-default-features --target wasm32-unknown-unknown
    cargo check -p fln-ast --target wasm32-unknown-unknown
    cargo check -p fln-ast --features serde --target wasm32-unknown-unknown
    cargo check -p fln --no-default-features --target wasm32-unknown-unknown
    cargo check -p fln --no-default-features --features macros --target wasm32-unknown-unknown
    cargo check -p fln --no-default-features --features serde --target wasm32-unknown-unknown

# Inspect files packaged into each publishable crate tarball
package-check:
    for crate in fln-literals fln-ast fln-macros fln fln-cli; do echo "=== $crate ===" && cargo package -p "$crate" --list --allow-dirty || exit $?; done

# Run literal and AST parsing benchmarks
bench:
    cargo bench -p fln-literals --bench literals
    cargo bench -p fln-ast --bench parse

# Verify fuzz targets compile on nightly
fuzz-check:
    cargo +nightly check --manifest-path fuzz/Cargo.toml --bins

# Run a cargo-fuzz target for TIME seconds (e.g. `just fuzz format_roundtrip 30`)
fuzz TARGET TIME="30":
    cargo +nightly fuzz run {{TARGET}} --fuzz-dir fuzz -- -max_total_time={{TIME}}

# Run all test suites
test: unit feature-test

# Full CI check suite
check: lint no-std test doc
