//! Drop-in CLI replacement for the Python `local_dns_server.py`. Same flags
//! so existing playstation_studio launch code keeps working while the Tauri
//! shell is wired up.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use ps5pkg_selfhost_dns::{load_records, serve, DEFAULT_PORT, DEFAULT_TTL};

fn main() -> ExitCode {
    let mut records: Option<PathBuf> = None;
    let mut port: u16 = DEFAULT_PORT;
    let mut ttl: u32 = DEFAULT_TTL;
    let mut upstream: Option<String> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--records" => records = args.next().map(PathBuf::from),
            "--port" => port = args.next().and_then(|v| v.parse().ok()).unwrap_or(port),
            "--ttl" => ttl = args.next().and_then(|v| v.parse().ok()).unwrap_or(ttl),
            "--upstream" => upstream = args.next(),
            "-h" | "--help" => {
                println!("usage: local-dns-server --records <path> [--port N] [--ttl S] [--upstream IP]");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("[-] unknown arg: {other}");
                return ExitCode::from(2);
            }
        }
    }

    let Some(records_path) = records else {
        eprintln!("[-] --records <path> is required");
        return ExitCode::from(2);
    };

    let table = match load_records(&records_path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("[-] {e}");
            return ExitCode::from(1);
        }
    };
    if table.is_empty() {
        eprintln!("[-] No enabled records in {}", records_path.display());
        return ExitCode::from(1);
    }

    // Match the Python server's startup banner so the GUI's `_verify_dns_started()`
    // text check (`"[+] Local DNS running"`) keeps passing untouched.
    println!("[+] Local DNS running on UDP {port}");
    println!(
        "[+] {} record(s): {}",
        table.len(),
        table
            .iter()
            .map(|(d, ip)| format!("{d} -> {ip}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    match &upstream {
        Some(up) => println!("[+] Unmatched domains forwarded to {up}"),
        None => println!("[+] Unmatched domains: NXDOMAIN (nothing else resolves while this runs)"),
    }
    println!("[+] Point a device's DNS setting at this PC's IP. Ctrl+C to stop.");

    let stop = Arc::new(AtomicBool::new(false));
    let stop_handler = Arc::clone(&stop);
    let _ = ctrlc_once(move || stop_handler.store(true, std::sync::atomic::Ordering::Relaxed));

    match serve(table, port, ttl, upstream.as_deref(), stop) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("[-] {e}");
            ExitCode::from(1)
        }
    }
}

/// Minimal Ctrl+C handler without pulling in the `ctrlc` crate — on unix we
/// register SIGINT/SIGTERM via `libc`, and on Windows the recv-loop timeout
/// plus the OS kill signal is enough for the GUI launcher's `.stop()` path.
#[cfg(unix)]
fn ctrlc_once<F: FnMut() + Send + 'static>(mut f: F) -> std::io::Result<()> {
    use std::sync::Mutex;
    // Store the callback in a static so the `extern "C"` signal handler can
    // reach it without capturing anything.
    static CB: Mutex<Option<Box<dyn FnMut() + Send>>> = Mutex::new(None);
    *CB.lock().unwrap() = Some(Box::new(move || f()));
    extern "C" fn handler(_: libc::c_int) {
        if let Some(cb) = CB.lock().unwrap().as_mut() {
            cb();
        }
    }
    unsafe {
        libc::signal(libc::SIGINT, handler as *const () as libc::sighandler_t);
        libc::signal(libc::SIGTERM, handler as *const () as libc::sighandler_t);
    }
    Ok(())
}

#[cfg(not(unix))]
fn ctrlc_once<F: FnMut() + Send + 'static>(_f: F) -> std::io::Result<()> {
    Ok(())
}
