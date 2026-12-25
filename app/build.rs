//! Build script: linker setup per target architecture.
//! ARM targets use link.x + defmt.x (and boards/pico2w-memory.x for RP2350;
//! Nucleo-U545RE gets memory.x from embassy-stm32's `memory-x` feature).
//! Xtensa (ESP32-S3) and RISC-V (ESP32-S31) use linkall.x + defmt.x via .cargo/config.toml.

fn main() {
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if arch == "arm" {
        if std::env::var_os("CARGO_FEATURE_PICO2W").is_some() {
            let out = std::path::PathBuf::from(
                std::env::var("OUT_DIR").expect("OUT_DIR must be set by Cargo"),
            );
            std::fs::copy("../boards/pico2w-memory.x", out.join("memory.x"))
                .expect("copy pico2w-memory.x to OUT_DIR");
            println!("cargo:rustc-link-search={}", out.display());
            println!("cargo:rerun-if-changed=../boards/pico2w-memory.x");
        }

        println!("cargo:rustc-link-arg-bins=--nmagic");
        println!("cargo:rustc-link-arg-bins=-Tlink.x");
        println!("cargo:rustc-link-arg-bins=-Tdefmt.x");
    }
}
