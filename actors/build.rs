//! Stage pre-compiled `../smc/*.smct` statechart modules into `$OUT_DIR/<name>.rs`.
//!
//! Readers who edit `../smc/<name>.smc` can generate the updated `.smct` file
//! using the free companion web compiler (or configure `FLS_API_KEY` for cloud sync).

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let smc_dir = PathBuf::from("../smc");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by Cargo"));

    println!("cargo:rerun-if-changed=../smc");
    println!("cargo:rerun-if-env-changed=FLS_API_KEY");

    let entries = match fs::read_dir(&smc_dir) {
        Ok(e) => e,
        Err(_) => return,
    };

    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("smct") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());

        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("machine");
        let smc_source = smc_dir.join(format!("{stem}.smc"));
        if smc_source.exists() {
            println!("cargo:rerun-if-changed={}", smc_source.display());
            if env::var_os("FLS_API_KEY").is_none() {
                if let (Ok(smc_meta), Ok(smct_meta)) =
                    (fs::metadata(&smc_source), fs::metadata(&path))
                {
                    if let (Ok(smc_time), Ok(smct_time)) =
                        (smc_meta.modified(), smct_meta.modified())
                    {
                        if smc_time > smct_time {
                            println!(
                                "cargo:warning={}.smc is newer than {}.smct — compile it via the FlowSorcery web compiler or set FLS_API_KEY",
                                stem, stem
                            );
                        }
                    }
                }
            }
        }

        let rust = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
        let out_file = out_dir.join(format!("{stem}.rs"));
        fs::write(&out_file, rust)
            .unwrap_or_else(|e| panic!("failed to write {}: {e}", out_file.display()));
    }
}
