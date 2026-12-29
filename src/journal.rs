use appliance_sdk::observe::{JournalFilter, Record, Severity, Stream};
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const SEGMENT_BYTES: u64 = 256 * 1024;
const SEGMENTS: usize = 3;
const MEMORY_RECORDS: usize = 512;

#[derive(Default)]
pub struct Journal {
    disk: Option<Disk>,
    records: VecDeque<Record>,
}

impl Journal {
    pub fn open() -> Self {
        let disk = ["/var/log/appliance-journal", "/run/appliance-journal"]
            .into_iter()
            .find_map(|path| {
                let path = Path::new(path);
                trusted_directory(path, 0o700)
                    .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700)))
                    .and_then(|()| Disk::open(path))
                    .ok()
            });
        Self {
            disk,
            records: VecDeque::new(),
        }
    }

    pub fn event(&mut self, service: Option<&str>, severity: Severity, message: &str) {
        self.record(service, severity, Stream::System, message);
    }

    pub fn record(
        &mut self,
        service: Option<&str>,
        severity: Severity,
        stream: Stream,
        message: &str,
    ) {
        let timestamp_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_millis() as u64);
        let mut end = message.len().min(appliance_sdk::observe::MAX_MESSAGE);
        while !message.is_char_boundary(end) {
            end -= 1;
        }
        let record = Record {
            timestamp_ms,
            severity,
            stream,
            service: service.map(str::to_owned),
            message: message[..end].into(),
        };
        if let Some(disk) = &mut self.disk
            && let Err(error) = disk.append(&record)
        {
            eprintln!("appliance-init: journal storage unavailable: {error}");
            self.disk = None;
        }
        if self.records.len() == MEMORY_RECORDS {
            self.records.pop_front();
        }
        self.records.push_back(record);
    }

    pub fn close(&mut self) {
        // Release the append descriptor before PID 1 remounts /data read-only.
        self.disk = None;
    }

    pub fn query(&self, filter: &JournalFilter) -> io::Result<String> {
        let mut matches = VecDeque::new();
        let mut keep = |record: Record| {
            if filter.matches(&record) {
                if matches.len() == filter.limit {
                    matches.pop_front();
                }
                matches.push_back(record);
            }
        };
        if let Some(disk) = &self.disk {
            for index in (0..SEGMENTS).rev() {
                let file = match open_log(&disk.segment(index), false, 0o600) {
                    Ok(file) => file,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error),
                };
                for line in BufReader::new(file.take(SEGMENT_BYTES)).lines() {
                    if let Ok(record) = Record::decode(&line?) {
                        keep(record);
                    }
                }
            }
        } else {
            for record in &self.records {
                keep(Record {
                    timestamp_ms: record.timestamp_ms,
                    severity: record.severity,
                    stream: record.stream,
                    service: record.service.clone(),
                    message: record.message.clone(),
                });
            }
        }
        let mut reply = String::from("OK v1 journal\n");
        for record in matches {
            reply.push_str(&record.encode());
            reply.push('\n');
        }
        Ok(reply)
    }
}

struct Disk {
    root: PathBuf,
    file: File,
    size: u64,
}
impl Disk {
    fn open(root: &Path) -> io::Result<Self> {
        let file = open_log(&root.join("journal.0"), true, 0o600)?;
        let size = file.metadata()?.len();
        Ok(Self {
            root: root.to_owned(),
            file,
            size,
        })
    }
    fn segment(&self, index: usize) -> PathBuf {
        self.root.join(format!("journal.{index}"))
    }
    fn append(&mut self, record: &Record) -> io::Result<()> {
        let line = record.encode() + "\n";
        if self.size.saturating_add(line.len() as u64) > SEGMENT_BYTES {
            rotate(&self.root)?;
            self.file = open_log(&self.segment(0), true, 0o600)?;
            self.size = 0;
        }
        self.file.write_all(line.as_bytes())?;
        self.size += line.len() as u64;
        Ok(())
    }
}

fn rotate(root: &Path) -> io::Result<()> {
    for index in (0..SEGMENTS - 1).rev() {
        match fs::rename(
            root.join(format!("journal.{index}")),
            root.join(format!("journal.{}", index + 1)),
        ) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

// Check each parent before using its children as root. The checked ancestors
// cannot subsequently be replaced by an unprivileged guest process.
pub fn trusted_directory(path: &Path, mode: u32) -> io::Result<()> {
    let parents: Vec<_> = path.ancestors().collect();
    for directory in parents.into_iter().rev() {
        let metadata = match directory.symlink_metadata() {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::DirBuilder::new()
                    .mode(if directory == path { mode } else { 0o755 })
                    .create(directory)?;
                directory.symlink_metadata()?
            }
            Err(error) => return Err(error),
        };
        if !metadata.is_dir() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0 {
            return Err(io::Error::other(format!(
                "unsafe directory {} (uid {}, mode {:o})",
                directory.display(),
                metadata.uid(),
                metadata.mode() & 0o7777
            )));
        }
    }
    Ok(())
}

pub fn open_log(path: &Path, append: bool, mode: u32) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(!append)
        .write(append)
        .append(append)
        .create(append)
        .mode(mode)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.uid() != 0
        || metadata.nlink() != 1
        || metadata.mode() & 0o022 != 0
    {
        return Err(io::Error::other(format!(
            "unsafe log file {}",
            path.display()
        )));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_keeps_only_the_current_and_two_previous_segments() {
        let root =
            std::env::temp_dir().join(format!("appliance-journal-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        for number in 0..8 {
            rotate(&root).unwrap();
            fs::write(root.join("journal.0"), number.to_string()).unwrap();
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), SEGMENTS);
        for index in 0..SEGMENTS {
            assert_eq!(
                fs::read_to_string(root.join(format!("journal.{index}"))).unwrap(),
                (7 - index).to_string()
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
}
