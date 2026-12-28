use crate::{STORAGE_MOUNTED, supervision::Service};
use std::{fs, sync::atomic::Ordering};

fn numeric(value: Option<&str>) -> Option<u64> {
    value?.parse().ok()
}

fn printable(value: Option<u64>) -> String {
    value.map_or_else(|| "-".into(), |number| number.to_string())
}

pub fn system() -> String {
    let uptime = fs::read_to_string("/proc/uptime").ok().and_then(|value| {
        let seconds: f64 = value.split_whitespace().next()?.parse().ok()?;
        Some((seconds * 1000.) as u64)
    });
    let (busy, total) = fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|value| cpu(&value))
        .map_or((None, None), |(busy, total)| (Some(busy), Some(total)));
    let memory = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let memory_field = |name| {
        memory.lines().find_map(|line| {
            let value = line.strip_prefix(name)?;
            numeric(value.split_whitespace().next()).map(|n| n.saturating_mul(1024))
        })
    };
    let (disk, available_disk) = if STORAGE_MOUNTED.load(Ordering::SeqCst) {
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        if unsafe { libc::statvfs(c"/data".as_ptr(), stat.as_mut_ptr()) } == 0 {
            let stat = unsafe { stat.assume_init() };
            (
                Some(stat.f_blocks.saturating_mul(stat.f_frsize)),
                Some(stat.f_bavail.saturating_mul(stat.f_frsize)),
            )
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    let (rx, tx) = fs::read_to_string("/proc/net/dev")
        .ok()
        .and_then(|value| network(&value))
        .map_or((None, None), |(rx, tx)| (Some(rx), Some(tx)));
    let fields = [
        uptime,
        busy,
        total,
        memory_field("MemTotal:"),
        memory_field("MemAvailable:"),
        disk,
        available_disk,
        rx,
        tx,
    ];
    format!(
        "OK v1 {}\n",
        fields
            .into_iter()
            .map(printable)
            .collect::<Vec<_>>()
            .join(" ")
    )
}

pub fn service(service: &Service) -> String {
    let pid = service.pid();
    let (cpu, rss) = pid
        .and_then(|pid| fs::read_to_string(format!("/proc/{pid}/stat")).ok())
        .and_then(|stat| process(&stat))
        .map_or((None, None), |(cpu, rss)| {
            let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            (
                Some(cpu),
                (page_size > 0).then(|| rss.saturating_mul(page_size as u64)),
            )
        });
    format!(
        "OK v1 {} {} {} {} {} {}\n",
        service.phase().token(),
        printable(pid.map(|pid| pid as u64)),
        service.restarts(),
        printable(service.uptime_ms()),
        printable(cpu),
        printable(rss)
    )
}

fn cpu(stat: &str) -> Option<(u64, u64)> {
    let values: Vec<u64> = stat
        .lines()
        .next()?
        .strip_prefix("cpu ")?
        .split_whitespace()
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    let total: u64 = values.iter().sum();
    let idle = values
        .get(3)?
        .saturating_add(values.get(4).copied().unwrap_or(0));
    Some((total.saturating_sub(idle), total))
}

fn network(stat: &str) -> Option<(u64, u64)> {
    let mut totals = None;
    for (_, fields) in stat.lines().filter_map(|line| line.split_once(':')) {
        let mut values = fields.split_whitespace();
        let rx = numeric(values.next())?;
        let tx = numeric(values.nth(7))?;
        let (old_rx, old_tx): (u64, u64) = totals.unwrap_or_default();
        totals = Some((old_rx.saturating_add(rx), old_tx.saturating_add(tx)));
    }
    totals
}

fn process(stat: &str) -> Option<(u64, u64)> {
    // The command name can contain spaces and closing parentheses.
    let fields: Vec<_> = stat
        .rsplit_once(')')?
        .1
        .split_whitespace()
        .take(22)
        .collect();
    Some((
        numeric(fields.get(11).copied())?.saturating_add(numeric(fields.get(12).copied())?),
        numeric(fields.get(21).copied())?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proc_counters_exclude_duplicate_guest_ticks_and_parse_process_names() {
        assert_eq!(cpu("cpu 10 2 3 40 5 6 7 8 800 0"), Some((36, 81)));
        assert_eq!(
            network("eth0: 5 0 0 0 0 0 0 0 10\nlo: 2 0 0 0 0 0 0 0 3"),
            Some((7, 13))
        );
        assert_eq!(
            process("10 (a ) name) S 1 1 0 0 0 0 0 0 0 0 5 6 0 0 0 0 0 0 0 0 20"),
            Some((11, 20))
        );
    }
}
