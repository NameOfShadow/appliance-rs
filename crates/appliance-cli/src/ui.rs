use std::{
    env,
    fmt::Display,
    io::{self, IsTerminal},
};

fn paint(label: &str, code: &str, tty: bool) -> String {
    if tty
        && env::var_os("NO_COLOR").is_none()
        && env::var_os("CI").is_none()
        && env::var("TERM").as_deref() != Ok("dumb")
    {
        format!("\x1b[{code}m{label}\x1b[0m")
    } else {
        label.into()
    }
}
pub fn section(name: &str) {
    println!("{}", paint(name, "1", io::stdout().is_terminal()));
}
pub fn line(label: &str, value: impl Display) {
    let color = match label {
        "OK" => "32",
        "WARN" => "33",
        "MISSING" => "31",
        _ => "36",
    };
    let width = env::var("COLUMNS")
        .ok()
        .and_then(|x| x.parse::<usize>().ok())
        .unwrap_or(80);
    let gap = if width < 60 {
        1
    } else {
        9usize.saturating_sub(label.len()).max(1)
    };
    println!(
        "  {}{}{value}",
        paint(label, color, io::stdout().is_terminal()),
        " ".repeat(gap)
    );
}
pub fn error(e: impl Display) {
    eprintln!(
        "{} {e}",
        paint("appliance:", "1;31", io::stderr().is_terminal())
    );
}
pub fn help(focus: Option<&str>) {
    section(&format!("appliance {}  |  Linux x86_64", super::VERSION));
    if focus.is_none() {
        println!("Usage: appliance <command> [options]");
    }
    for (group, commands) in [
        (
            "Project",
            &[
                "new [NAME] [DIRECTORY] [--name NAME] [--directory DIRECTORY] [--template minimal|router|firewall] [--sdk rust] [--non-interactive]",
                "add command|service NAME [--layout file|module]",
                "doctor [--build] [--run] [--format iso|ova|both] [--provider virtualbox|qemu]",
                "prepare",
                "commands",
                "build [--format iso|ova|both] [--rebuild-kernel]",
                "export FILE.iso|FILE.ova",
            ][..],
        ),
        (
            "Virtual machines",
            &[
                "run [--provider virtualbox|qemu] [--recreate] [--headless] [--dev-exec] [--enroll ACCOUNT]",
                "exec [--timeout SECONDS] -- COMMAND [ARG ...]",
                "stop [--force] [--timeout SECONDS]",
                "remove",
            ][..],
        ),
        (
            "Local releases",
            &[
                "release NAME [--sign-key FILE]",
                "activate NAME [--verify-key FILE]",
            ][..],
        ),
        (
            "Backend",
            &[
                "backend list",
                "backend install PATH|VERSION [--sha256 HASH]",
                "backend pack FILE.tar.gz",
                "backend export DIRECTORY",
            ][..],
        ),
    ] {
        let mut heading = false;
        for command in commands {
            if focus.is_some() && focus != command.split_whitespace().next() {
                continue;
            }
            if !heading {
                section(group);
                heading = true;
            }
            let mut width = 11;
            let cols = env::var("COLUMNS")
                .ok()
                .and_then(|c| c.parse::<usize>().ok())
                .unwrap_or(80)
                .clamp(32, 120);
            print!("  appliance");
            // Keep each option and its values together when wrapping help.
            for word in command.split_inclusive(']').map(str::trim) {
                if width + 1 + word.len() > cols {
                    print!("\n           ");
                    width = 11;
                }
                print!(" {word}");
                width += 1 + word.len();
            }
            println!();
        }
    }
    match focus {
        Some("build") => println!(
            "  ISO is the default. OVA uses a fresh disk and needs VirtualBox.\n  Output: .appliance/image.iso and optionally .appliance/image.ova"
        ),
        Some("doctor") => println!(
            "  Check the host and project. Select a format or provider to narrow the checks."
        ),
        Some("run") => println!(
            "  VirtualBox is the default. Use --recreate to keep the data disk and replace the VM."
        ),
        Some("stop") => {
            println!("  Request ACPI shutdown. After the timeout the VM powers off forcibly.")
        }
        Some("backend") => println!("  Manage cached SDK, kernel and runtime packages."),
        Some("commands") => println!("  Show BusyBox links and compiled applets for this project."),
        Some("prepare") => println!("  Restore the project SDK link from its pinned backend."),
        Some("export") => println!(
            "  Copy the last build to a new file. OVA needs VirtualBox and uses a fresh disk."
        ),
        _ => line("Next", "appliance new my-app"),
    }
}

pub fn interactive() -> bool {
    io::stdout().is_terminal()
        && io::stderr().is_terminal()
        && env::var_os("CI").is_none()
        && env::var("TERM").as_deref() != Ok("dumb")
}

fn transfer_text(bytes: u64, total: Option<u64>, elapsed: f64) -> String {
    let rate = bytes as f64 / elapsed.max(0.001);
    let amount = |n: u64| {
        if n < 1_000_000 {
            format!("{n} B")
        } else {
            format!("{:.2} MB", n as f64 / 1e6)
        }
    };
    let speed = if rate >= 1e6 {
        format!("{:.2} MB/s", rate / 1e6)
    } else {
        format!("{:.1} kB/s", rate / 1e3)
    };
    if let Some(n) = total.filter(|&n| n > 0 && bytes <= n && bytes > 0) {
        let pct = bytes.saturating_mul(100) / n;
        let eta = ((n - bytes) as f64 / rate).ceil() as u64;
        format!(
            "{pct:3}%  {} / {}  {speed}  ETA {eta}s",
            amount(bytes),
            amount(n)
        )
    } else {
        format!("{}  {speed}", amount(bytes))
    }
}

pub struct Transfer {
    start: std::time::Instant,
    last: Option<std::time::Instant>,
    width: usize,
}
impl Transfer {
    pub fn new() -> Self {
        Self {
            start: std::time::Instant::now(),
            last: None,
            width: 0,
        }
    }
    pub fn update(&mut self, bytes: u64, total: Option<u64>) {
        use std::io::Write;
        if !interactive() || self.last.is_some_and(|t| t.elapsed().as_millis() < 180) {
            return;
        }
        self.last = Some(std::time::Instant::now());
        let text = transfer_text(bytes, total, self.start.elapsed().as_secs_f64());
        let cols = env::var("COLUMNS")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(80usize);
        if text.len() + 4 >= cols {
            return;
        }
        self.width = self.width.max(text.len());
        eprint!("\r  {text:width$}", width = self.width);
        let _ = io::stderr().flush();
    }
    pub fn finish(mut self, bytes: u64, total: Option<u64>) {
        self.clear();
        line(
            "Received",
            transfer_text(bytes, total, self.start.elapsed().as_secs_f64()),
        );
    }
    fn clear(&mut self) {
        if self.width != 0 {
            eprint!("\r  {:width$}\r", "", width = self.width);
            self.width = 0;
        }
    }
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.clear();
    }
}

#[test]
fn progress_handles_known_unknown_and_zero_lengths() {
    assert_eq!(
        transfer_text(2_000_000, Some(4_000_000), 2.0),
        " 50%  2.00 MB / 4.00 MB  1.00 MB/s  ETA 2s"
    );
    assert_eq!(transfer_text(500, None, 1.0), "500 B  0.5 kB/s");
    assert!(!transfer_text(0, Some(0), 0.0).contains("ETA"));
}
