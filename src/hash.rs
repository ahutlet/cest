use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::Result;

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

pub fn sha256_file(path: &Path) -> Result<String> {
    let context = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = File::open(path).map_err(context)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = file.read(&mut buf).map_err(context)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Finds the file a command will run. A bare name is looked up on PATH.
pub fn find_program(program: &Path) -> Result<PathBuf> {
    let candidates: Vec<PathBuf> = if program.components().count() > 1 {
        vec![program.to_path_buf()]
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .collect()
    };
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
        let exe = candidate.with_extension("exe");
        if cfg!(windows) && candidate.extension().is_none() && exe.is_file() {
            return Ok(exe);
        }
    }
    Err(format!("{} not found", program.display()).into())
}
