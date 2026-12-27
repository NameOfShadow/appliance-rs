//! Local file-to-socket comparison; not a NIC/AF_XDP benchmark.
use std::{
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::Instant,
};
fn main() -> std::io::Result<()> {
    let path = std::env::temp_dir().join(format!("appliance-copy-bench-{}", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    let block = vec![42u8; 65536];
    for _ in 0..512 {
        file.write_all(&block)?;
    }
    drop(file);
    let result = (|| -> std::io::Result<()> {
        for zero in [false, true] {
            let (mut output, mut input) = UnixStream::pair()
                .map_err(|e| std::io::Error::other(format!("socketpair: {e}")))?;
            let receiver = std::thread::spawn(move || -> std::io::Result<u64> {
                let mut buffer = [0; 65536];
                let mut total = 0;
                loop {
                    let n = input.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    if !buffer[..n].iter().all(|b| *b == 42) {
                        return Err(std::io::Error::other("payload mismatch"));
                    }
                    total += n as u64;
                }
                Ok(total)
            });
            let start = Instant::now();
            let mut source = fs::File::open(&path)
                .map_err(|e| std::io::Error::other(format!("open source: {e}")))?;
            let mut total = 0;
            if zero {
                loop {
                    let n = appliance_sdk::zerocopy::send_file_chunk(
                        &source,
                        &output,
                        &mut total,
                        1024 * 1024,
                    )?;
                    if n == 0 {
                        break;
                    }
                }
            } else {
                let mut buffer = [0; 65536];
                loop {
                    let n = source.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    output
                        .write_all(&buffer[..n])
                        .map_err(|e| std::io::Error::other(format!("buffered write: {e}")))?;
                    total += n as u64;
                }
            }
            drop(output);
            let received = receiver.join().unwrap()?;
            if received != total || total != 32 * 1024 * 1024 {
                return Err(std::io::Error::other("size mismatch"));
            }
            println!(
                "{}: {} bytes, {:.3} ms, {:.1} MiB/s",
                if zero { "sendfile" } else { "buffered" },
                total,
                start.elapsed().as_secs_f64() * 1000.0,
                32.0 / start.elapsed().as_secs_f64()
            );
        }
        Ok(())
    })();
    fs::remove_file(path)?;
    result
}
