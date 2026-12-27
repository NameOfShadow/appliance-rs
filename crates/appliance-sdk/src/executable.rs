//! Minimal guest executable validation before adding a command to an image.
use std::{fs, io, path::Path};
pub fn validate_guest_executable(source: &Path, rootfs: &Path) -> io::Result<()> {
    let b = fs::read(source)?;
    let bad = |s| io::Error::new(io::ErrorKind::InvalidData, s);
    if b.starts_with(b"#!") {
        let line = std::str::from_utf8(b.split(|x| *x == b'\n').next().unwrap_or(&[]))
            .map_err(|_| bad("invalid script interpreter"))?;
        let interpreter = line[2..]
            .split_whitespace()
            .next()
            .ok_or_else(|| bad("missing script interpreter"))?;
        if !interpreter.starts_with('/')
            || !rootfs.join(interpreter.trim_start_matches('/')).exists()
        {
            return Err(bad("script interpreter is absent from rootfs"));
        }
        return Ok(());
    }
    if b.len() < 64
        || &b[..4] != b"\x7fELF"
        || b[4] != 2
        || b[5] != 1
        || u16::from_le_bytes([b[18], b[19]]) != 62
    {
        return Err(bad(
            "expected an x86_64 little-endian ELF executable or script",
        ));
    }
    if ![2, 3].contains(&u16::from_le_bytes([b[16], b[17]])) {
        return Err(bad("ELF is not an executable or PIE"));
    }
    let offset = u64::from_le_bytes(b[32..40].try_into().unwrap());
    let size = u16::from_le_bytes(b[54..56].try_into().unwrap()) as u64;
    let count = u16::from_le_bytes(b[56..58].try_into().unwrap()) as u64;
    if count > 0 && size < 56 {
        return Err(bad("invalid ELF program header size"));
    }
    for i in 0..count {
        let start = offset
            .checked_add(i * size)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| bad("invalid ELF headers"))?;
        let header = b
            .get(
                start
                    ..start
                        .checked_add(56)
                        .ok_or_else(|| bad("invalid ELF headers"))?,
            )
            .ok_or_else(|| bad("truncated ELF header"))?;
        if u32::from_le_bytes(header[..4].try_into().unwrap()) == 3 {
            let pos = usize::try_from(u64::from_le_bytes(header[8..16].try_into().unwrap()))
                .map_err(|_| bad("invalid interpreter offset"))?;
            let len = usize::try_from(u64::from_le_bytes(header[32..40].try_into().unwrap()))
                .map_err(|_| bad("invalid interpreter size"))?;
            let text = b
                .get(
                    pos..pos
                        .checked_add(len)
                        .ok_or_else(|| bad("invalid interpreter"))?,
                )
                .ok_or_else(|| bad("truncated interpreter"))?;
            let interpreter = std::str::from_utf8(
                text.strip_suffix(&[0])
                    .ok_or_else(|| bad("unterminated interpreter"))?,
            )
            .map_err(|_| bad("invalid interpreter"))?;
            if !interpreter.starts_with('/')
                || interpreter.contains("..")
                || !rootfs.join(interpreter.trim_start_matches('/')).exists()
            {
                return Err(bad(
                    "ELF dynamic loader is absent from rootfs; build statically or install the loader and libraries",
                ));
            }
        }
    }
    Ok(())
}
