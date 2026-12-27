//! Linux zero-copy primitives. sendfile avoids a user-space payload buffer;
//! kernel/driver internals may still copy. This is not an AF_XDP packet engine.
use std::{fs::File, io, os::fd::AsRawFd};
unsafe extern "C" {
    fn sendfile(out_fd: i32, in_fd: i32, offset: *mut i64, count: usize) -> isize;
}
/// Transfer one chunk from a file to a compatible socket/file descriptor.
/// The file's shared cursor is unchanged. `offset` advances only by bytes sent.
/// Short writes are normal. Nonblocking callers retry WouldBlock using their
/// event loop; no hidden buffered fallback is performed.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub fn send_file_chunk(
    source: &File,
    destination: &impl AsRawFd,
    offset: &mut u64,
    limit: usize,
) -> io::Result<usize> {
    let mut position = i64::try_from(*offset)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "offset exceeds Linux off_t"))?;
    if limit == 0 {
        return Ok(0);
    }
    loop {
        let count = unsafe {
            sendfile(
                destination.as_raw_fd(),
                source.as_raw_fd(),
                &mut position,
                limit.min(0x7ffff000),
            )
        };
        if count >= 0 {
            *offset = position as u64;
            return Ok(count as usize);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}
