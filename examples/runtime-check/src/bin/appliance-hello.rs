fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("migrate") => {
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open("/srv/migration-count")?;
            file.write_all(b"applied\n")?;
            file.sync_all()?;
            println!("MIGRATION_OK");
        }
        Some("platform") => {
            use std::{
                io::{Read, Write},
                net::{TcpListener, TcpStream},
            };
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            let client = std::thread::spawn(move || {
                let mut stream = TcpStream::connect(address).unwrap();
                stream.write_all(b"ping").unwrap();
                let mut bytes = [0; 4];
                stream.read_exact(&mut bytes).unwrap();
                assert_eq!(&bytes, b"pong");
            });
            let (mut stream, _) = listener.accept()?;
            let mut bytes = [0; 4];
            stream.read_exact(&mut bytes)?;
            assert_eq!(&bytes, b"ping");
            stream.write_all(b"pong")?;
            client.join().unwrap();
            unsafe extern "C" {
                fn epoll_create1(flags: i32) -> i32;
                fn timerfd_create(clock: i32, flags: i32) -> i32;
                fn eventfd(initial: u32, flags: i32) -> i32;
                fn close(fd: i32) -> i32;
            }
            for fd in [
                unsafe { epoll_create1(0x80000) },
                unsafe { timerfd_create(1, 0x80000) },
                unsafe { eventfd(0, 0x80000) },
            ] {
                if fd < 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                unsafe {
                    close(fd);
                }
            }
            println!("PLATFORM_IO_OK loopback threads epoll timerfd eventfd");
        }
        Some("ignore-term") => {
            unsafe extern "C" {
                fn signal(signal: i32, handler: usize) -> usize;
            }
            unsafe {
                signal(15, 1);
            }
            println!("IGNORE_TERM_READY");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        Some("identity") => {
            assert!(appliance_sdk::observe::system_metrics().is_err());
            println!("OBSERVABILITY_DENIED");
            let status = std::fs::read_to_string("/proc/self/status")?;
            for line in status
                .lines()
                .filter(|l| l.starts_with("Uid:") || l.starts_with("Gid:"))
            {
                println!("{line}");
            }
        }
        Some("prepare") => {
            std::fs::write("/run/prepare.done", "yes")?;
            println!("PREPARE_OK");
        }
        Some("daemon") => {
            assert!(std::path::Path::new("/run/prepare.done").exists());
            println!(
                "WORKER_OK env={} cwd={}",
                std::env::var("TEST_MESSAGE")?,
                std::env::current_dir()?.display()
            );
            std::fs::write("/run/worker.ready", "yes")?;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        Some("gate") => {
            let now = std::time::Instant::now();
            std::fs::write(format!("/run/gate-{}.started", args[1]), "")?;
            while !std::path::Path::new(&format!("/run/gate-{}.started", args[2])).exists() {
                assert!(
                    now.elapsed() < std::time::Duration::from_secs(5),
                    "independent gate did not launch"
                );
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            std::fs::write(format!("/run/gate-{}.ready", args[1]), "")?;
            println!("GATE_READY {}", args[1]);
            pause();
        }
        Some("leaf") => {
            assert!(std::path::Path::new("/run/gate-a.ready").is_file());
            assert!(std::path::Path::new("/run/gate-b.ready").is_file());
            println!("DEPENDENCIES_READY");
            eprintln!("LEAF_STDERR");
            pause();
        }
        Some("bad-health") => {
            std::fs::write("/run/health.live", "")?;
            std::fs::write("/run/health.ready", "")?;
            std::thread::sleep(std::time::Duration::from_secs(1));
            std::fs::remove_file("/run/health.live")?;
            pause();
        }
        Some("control") => {
            println!(
                "{}",
                appliance_sdk::control::service_request(&args[1], &args[2])?
            );
        }
        _ => println!("Hello, Nos!"),
    }
    Ok(())
}

fn pause() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
}
