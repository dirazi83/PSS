//! Installs packages one at a time: consoles crash when several arrive at once.

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Result};
use serde::Serialize;

use crate::client::{self, InstallMethod, Reply};
use crate::FolderHttpServer;

/// The port the original app serves packages on.
const SERVE_PORT: u16 = 9999;
/// Lets the console finish one install before the next is sent.
const SETTLE: Duration = Duration::from_secs(4);
/// A PS5 that has not fetched anything for this long is left to get on with it.
const QUIET: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Serialize)]
pub struct Update {
    pub path: PathBuf,
    /// `working`, `done`, `sent` (the console has it, the result is unknown) or `failed`.
    pub state: &'static str,
    pub percent: u8,
    pub message: String,
}

#[derive(Default)]
pub struct Installer {
    /// Runs until the app closes: a console may still be downloading after the queue ends.
    server: Mutex<Option<FolderHttpServer>>,
    running: AtomicBool,
    stop: AtomicBool,
}

impl Installer {
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Blocks until every package is dealt with. Call from a blocking thread of a Tokio runtime.
    pub fn run(
        &self,
        method: InstallMethod,
        console: SocketAddr,
        paths: &[PathBuf],
        update: &dyn Fn(&Update),
    ) -> Result<Vec<Update>> {
        ensure!(!self.running.swap(true, Ordering::Relaxed), "Packages are already being installed.");
        self.stop.store(false, Ordering::Relaxed);
        let result = self.run_all(method, console, paths, update);
        self.running.store(false, Ordering::Relaxed);
        result
    }

    fn run_all(
        &self,
        method: InstallMethod,
        console: SocketAddr,
        paths: &[PathBuf],
        update: &dyn Fn(&Update),
    ) -> Result<Vec<Update>> {
        client::check(console)?;
        let mut results = Vec::new();
        for (index, path) in paths.iter().enumerate() {
            if index > 0 {
                let settled = Instant::now() + SETTLE;
                while Instant::now() < settled && !self.stopped() {
                    sleep(Duration::from_millis(100));
                }
            }
            if self.stopped() {
                break;
            }
            let progress = |percent, message: String| {
                update(&Update { path: path.clone(), state: "working", percent, message });
            };
            let (state, percent, message) = match self.install(method, console, path, &progress) {
                Ok((state, message)) => (state, 100, message.into()),
                Err(error) => ("failed", 0, format!("{error:#}")),
            };
            let result = Update { path: path.clone(), state, percent, message };
            update(&result);
            results.push(result);
        }
        Ok(results)
    }

    fn install(
        &self,
        method: InstallMethod,
        console: SocketAddr,
        path: &Path,
        progress: &dyn Fn(u8, String),
    ) -> Result<(&'static str, &'static str)> {
        const LEFT_RUNNING: (&str, &str) = ("sent", "Not followed any more; the console carries on");
        let size = std::fs::metadata(path)?.len();
        progress(0, "Sending…".into());
        let (host, url) = (local_ip(console)?, self.share(path)?);
        let port = self.server.lock().unwrap().as_ref().map_or(0, |server| server.port);
        match client::install(method, console, &format!("http://{}{url}", SocketAddr::new(host, port)))? {
            Reply::AlreadyInstalled => Ok(("done", "Already installed")),
            Reply::Task(task) => {
                let mut misses = 0;
                loop {
                    if self.stopped() {
                        return Ok(LEFT_RUNNING);
                    }
                    match client::task_progress(console, task) {
                        Ok(status) => {
                            let status = status?;
                            misses = 0;
                            progress(percent(status.sent, status.total), time_left(status.seconds_left));
                            if status.sent > 0 && status.seconds_left == 0 {
                                return Ok(("done", "Installed"));
                            }
                        }
                        // One lost answer does not end a long download.
                        Err(error) if misses == 5 => bail!("Lost contact with the PS4 ({error:#})"),
                        Err(_) => misses += 1,
                    }
                    sleep(Duration::from_secs(1));
                }
            }
            Reply::Accepted => {
                let (mut last, mut since) = (0, Instant::now());
                loop {
                    let sent = self.server.lock().unwrap().as_ref().map_or(0, |server| server.sent(&url));
                    if sent >= size {
                        return Ok(("done", "Downloaded; the PS5 finishes the install"));
                    }
                    if self.stopped() {
                        return Ok(LEFT_RUNNING);
                    }
                    if sent > last {
                        (last, since) = (sent, Instant::now());
                    } else if since.elapsed() > QUIET {
                        return Ok(("sent", "Accepted, but the download is not moving; check the PS5"));
                    }
                    progress(percent(sent, size), "Downloading to the PS5".into());
                    sleep(Duration::from_millis(500));
                }
            }
        }
    }

    fn share(&self, path: &Path) -> Result<String> {
        let mut server = self.server.lock().unwrap();
        if server.is_none() {
            let runtime = tokio::runtime::Handle::current();
            *server = Some(runtime.block_on(async {
                match FolderHttpServer::start(None, SERVE_PORT).await {
                    Err(_) => FolderHttpServer::start(None, 0).await, // Port in use: take any free one.
                    started => started,
                }
            })?);
        }
        Ok(server.as_ref().unwrap().share(path))
    }
}

/// This computer's address as the console sees it.
pub(crate) fn local_ip(console: SocketAddr) -> Result<IpAddr> {
    let socket = UdpSocket::bind(if console.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
    socket.connect(console)?;
    Ok(socket.local_addr()?.ip())
}

fn percent(sent: u64, total: u64) -> u8 {
    (sent as f64 / total.max(1) as f64 * 100.0).min(100.0) as u8
}

fn time_left(seconds: u64) -> String {
    match seconds {
        0 => "Installing…".into(),
        s if s < 60 => format!("{s} s left"),
        s if s < 3600 => format!("{} min left", s.div_ceil(60)),
        s => format!("{} h {} min left", s / 3600, s % 3600 / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// A console that answers each connection with `reply(request)`.
    fn console(reply: impl Fn(&str) -> String + Send + 'static) -> SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
                let (mut request, mut buffer) = (Vec::new(), [0; 4096]);
                while let Ok(n @ 1..) = stream.read(&mut buffer) {
                    request.extend(&buffer[..n]);
                }
                if !request.is_empty() {
                    let _ = stream.write_all(reply(&String::from_utf8_lossy(&request)).as_bytes());
                }
            }
        });
        address
    }

    fn http(status: &str, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    }

    /// The package URL inside a request.
    fn url(request: &str) -> String {
        let request = urlencoding::decode(request).unwrap().into_owned();
        let start = request.rfind("http://").unwrap();
        request[start..start + request[start..].find(".pkg").unwrap() + 4].to_owned()
    }

    fn fetch(url: &str, range: &str) -> Vec<u8> {
        ureq::get(url).header("Range", range).call().unwrap().body_mut().read_to_vec().unwrap()
    }

    async fn install(method: InstallMethod, console: SocketAddr, path: PathBuf) -> Result<Vec<Update>> {
        tokio::task::spawn_blocking(move || Installer::default().run(method, console, &[path], &|_| {})).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn installs_on_each_console() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("My Game (™).pkg");
        std::fs::write(&path, vec![42u8; 3000]).unwrap();
        std::fs::write(folder.path().join("private.txt"), "secret").unwrap();

        // The PS4 reads the package, is refused anything else, and reports progress in hex.
        let ps4 = console(|request| {
            if request.contains("get_task_progress") {
                return http(
                    "200 OK",
                    r#"{"status":"success","error":0,"transferred":0xBB8,"length_total":0xBB8,"rest_sec":0}"#,
                );
            }
            let url = url(request);
            assert_eq!(fetch(&url, "bytes=10-19"), [42; 10]);
            let other = format!("{}/private.txt", &url[..url.find("/p/").unwrap()]);
            assert!(ureq::get(&other).call().is_err());
            http("200 OK", r#"{"status":"success","task_id":7}"#)
        });
        let results = install(InstallMethod::Ps4Rpi, ps4, path.clone()).await.unwrap();
        assert_eq!((results[0].state, results[0].message.as_str()), ("done", "Installed"));

        // The reason for a refusal survives an HTTP error status.
        let refusing = console(|_| http("500 Error", r#"{"status":"fail","error_code":0x80990004}"#));
        let results = install(InstallMethod::Ps4Rpi, refusing, path.clone()).await.unwrap();
        assert_eq!(results[0].state, "failed");
        assert!(results[0].message.contains("base game"), "{}", results[0].message);

        let v2 = console(|request| {
            let url = url(request);
            std::thread::spawn(move || fetch(&url, "bytes=0-"));
            http("200 OK", "SUCCESS: Task started")
        });
        assert_eq!(install(InstallMethod::Ps5DpiV2, v2, path.clone()).await.unwrap()[0].state, "done");

        let v1 = console(|request| {
            let url = url(request);
            std::thread::spawn(move || fetch(&url, "bytes=0-"));
            r#"{"res":"0"}"#.into()
        });
        assert_eq!(install(InstallMethod::Ps5DpiV1, v1, path.clone()).await.unwrap()[0].state, "done");

        let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        assert!(install(InstallMethod::Ps4Rpi, nobody, path).await.is_err());
    }
}
