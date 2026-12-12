//! 单查和批查共用的本地 HTTP 测试夹具。

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::Value;
use triage_net::{Cache, HttpClient, SiteLimiter, ThrottleConfig};

use super::ModrinthSource;

const REQUEST_LIMIT: u64 = 128 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) struct Server {
    pub(super) base: String,
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub(super) fn new(reply: impl Fn(&str, &Value) -> (u16, Value) + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let records = Arc::clone(&requests);
        let stopping = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !stopping.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream.set_read_timeout(Some(IO_TIMEOUT)).unwrap();
                        stream.set_write_timeout(Some(IO_TIMEOUT)).unwrap();
                        let Ok((line, request_body)) = read_request(&stream) else {
                            continue;
                        };
                        records
                            .lock()
                            .unwrap()
                            .push((line.clone(), request_body.clone()));
                        let (status, value) = reply(&line, &request_body);
                        let body = value.to_string();
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base,
            requests,
            stop,
            thread: Some(thread),
        }
    }

    pub(super) fn for_paths(reply: impl Fn(&str) -> (u16, Value) + Send + 'static) -> Self {
        Self::new(move |line, _| reply(request_path(line)))
    }

    pub(super) fn paths(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .map(|(line, _)| request_path(line).to_owned())
            .collect()
    }

    pub(super) fn count(&self) -> usize {
        self.requests.lock().unwrap().len()
    }

    pub(super) fn count_with_prefix(&self, prefix: &str) -> usize {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(line, _)| line.starts_with(prefix))
            .count()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let stopped = thread.join();
            if !thread::panicking() {
                stopped.unwrap();
            }
        }
    }
}

fn request_path(line: &str) -> &str {
    line.split_whitespace().nth(1).unwrap_or_default()
}

fn read_request(stream: &TcpStream) -> io::Result<(String, Value)> {
    let mut reader = BufReader::new(stream.take(REQUEST_LIMIT));
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut length = 0;
    let mut header = String::new();
    loop {
        header.clear();
        if reader.read_line(&mut header)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        if header == "\r\n" {
            break;
        }
        if let Some((key, value)) = header.split_once(':')
            && key.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().map_err(io::Error::other)?;
            if length > REQUEST_LIMIT as usize {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
    }
    let body = if length == 0 {
        Value::Null
    } else {
        let mut bytes = vec![0; length];
        reader.read_exact(&mut bytes)?;
        serde_json::from_slice(&bytes).map_err(io::Error::other)?
    };
    Ok((first.trim_end_matches(['\r', '\n']).to_owned(), body))
}

pub(super) fn client() -> HttpClient {
    HttpClient::new_loopback_fixture(
        SiteLimiter::new(ThrottleConfig {
            concurrency: 3,
            min_interval: Duration::ZERO,
        }),
        Cache::with_default_ttl(),
    )
    .unwrap()
}

pub(super) fn source(mirror: &Server, official: &Server) -> ModrinthSource {
    ModrinthSource {
        bases: [mirror.base.clone(), official.base.clone()],
    }
}
