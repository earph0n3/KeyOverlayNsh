//! Local HTTP control API for external tools (Stream Deck, OBS scripts, curl).
//!
//! The server binds to `127.0.0.1` only and runs on its own thread. Requests
//! are forwarded to the engine thread through a channel and answered there,
//! so window state and counters are only touched from the UI/engine thread.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

const READ_TIMEOUT: Duration = Duration::from_millis(300);
const REPLY_TIMEOUT: Duration = Duration::from_millis(800);
const MAX_REQUEST_BYTES: usize = 8192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    State,
    Show,
    Hide,
    Toggle,
    ToggleClickThrough,
    ToggleAlwaysOnTop,
    ResetCounters,
    NextPreset,
    SwitchPreset(String),
}

pub struct Request {
    pub command: Command,
    pub reply: SyncSender<Result<String, String>>,
}

struct Server {
    receiver: Receiver<Request>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    port: u16,
}

pub struct Controller {
    server: Option<Server>,
    requested: Option<u16>,
}

impl Default for Controller {
    fn default() -> Self {
        Self::new()
    }
}

impl Controller {
    pub fn new() -> Self {
        Self {
            server: None,
            requested: None,
        }
    }

    /// Starts, stops or restarts the server when `enabled`/`port` change.
    pub fn sync(&mut self, enabled: bool, port: u16) -> Result<(), String> {
        let wanted = enabled.then_some(port);
        if self.requested == wanted && (wanted.is_none() || self.server.is_some()) {
            return Ok(());
        }
        self.stop();
        self.requested = None;
        if let Some(port) = wanted {
            let server = Server::start(port)?;
            self.requested = Some(port);
            self.server = Some(server);
        }
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Some(mut server) = self.server.take() {
            server.stop.store(true, Ordering::Relaxed);
            if let Some(handle) = server.handle.take() {
                let _ = handle.join();
            }
        }
        self.requested = None;
    }

    pub fn try_recv(&self) -> Option<Request> {
        self.server
            .as_ref()
            .and_then(|server| server.receiver.try_recv().ok())
    }

    /// The actual bound port (useful when testing with port `0`).
    pub fn bound_port(&self) -> Option<u16> {
        self.server.as_ref().map(|server| server.port)
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Server {
    fn start(port: u16) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .map_err(|error| format!("Could not bind control API on 127.0.0.1:{port}: {error}"))?;
        let bound_port = listener
            .local_addr()
            .map_err(|error| format!("Could not read control API address: {error}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("Could not configure control API listener: {error}"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let (sender, receiver) = mpsc::channel::<Request>();
        let handle = thread::Builder::new()
            .name("keyoverlay-control".into())
            .spawn(move || serve(listener, sender, thread_stop))
            .map_err(|error| format!("Could not start control API thread: {error}"))?;
        Ok(Self {
            receiver,
            stop,
            handle: Some(handle),
            port: bound_port,
        })
    }
}

fn serve(listener: TcpListener, sender: Sender<Request>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => handle_connection(stream, &sender),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20));
            }
            Err(_) => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn handle_connection(mut stream: TcpStream, sender: &Sender<Request>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let _ = stream.set_write_timeout(Some(READ_TIMEOUT));

    let Some(first_line) = read_request_line(&mut stream) else {
        respond_json(&mut stream, 400, "Bad Request", r#"{"ok":false,"error":"invalid request"}"#);
        return;
    };
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");

    let route = match route(method, target) {
        Ok(route) => route,
        Err((status, message)) => {
            let body = error_json(message);
            respond_json(&mut stream, status, status_text(status), &body);
            return;
        }
    };
    match route {
        Route::Options => respond_empty(&mut stream, 204, "No Content"),
        Route::Help => respond_text(&mut stream, 200, "OK", HELP),
        Route::Command(command) => {
            let (reply, response) = mpsc::sync_channel(1);
            if sender.send(Request { command, reply }).is_err() {
                respond_json(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    r#"{"ok":false,"error":"control service stopped"}"#,
                );
                return;
            }
            match response.recv_timeout(REPLY_TIMEOUT) {
                Ok(Ok(body)) => respond_json(&mut stream, 200, "OK", &body),
                Ok(Err(error)) => {
                    let body = error_json(&error);
                    respond_json(&mut stream, 400, "Bad Request", &body);
                }
                Err(_) => respond_json(
                    &mut stream,
                    503,
                    "Service Unavailable",
                    r#"{"ok":false,"error":"control request timed out"}"#,
                ),
            }
        }
    }
}

fn read_request_line(stream: &mut TcpStream) -> Option<String> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 512];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                buffer.extend_from_slice(&chunk[..read]);
                if buffer.windows(4).any(|window| window == b"\r\n\r\n")
                    || buffer.len() >= MAX_REQUEST_BYTES
                {
                    break;
                }
            }
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock
                    || error.kind() == std::io::ErrorKind::TimedOut =>
            {
                break;
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&buffer);
    text.lines().next().map(|line| line.trim().to_string())
}

#[derive(Debug, PartialEq, Eq)]
enum Route {
    Options,
    Help,
    Command(Command),
}

fn route(method: &str, target: &str) -> Result<Route, (u16, &'static str)> {
    if method.eq_ignore_ascii_case("OPTIONS") {
        return Ok(Route::Options);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if method.eq_ignore_ascii_case("GET") {
        return match path {
            "/" | "/help" => Ok(Route::Help),
            "/state" => Ok(Route::Command(Command::State)),
            "/show" | "/hide" | "/toggle" | "/click-through/toggle" | "/always-on-top/toggle"
            | "/reset-counters" | "/next-preset" | "/preset" => Err((405, "method not allowed")),
            _ => Err((404, "not found")),
        };
    }
    if !method.eq_ignore_ascii_case("POST") {
        return Err((405, "method not allowed"));
    }
    match path {
        "/show" => Ok(Route::Command(Command::Show)),
        "/hide" => Ok(Route::Command(Command::Hide)),
        "/toggle" => Ok(Route::Command(Command::Toggle)),
        "/click-through/toggle" => Ok(Route::Command(Command::ToggleClickThrough)),
        "/always-on-top/toggle" => Ok(Route::Command(Command::ToggleAlwaysOnTop)),
        "/reset-counters" => Ok(Route::Command(Command::ResetCounters)),
        "/next-preset" => Ok(Route::Command(Command::NextPreset)),
        "/preset" => {
            let name = query_value(query, "name").unwrap_or_default();
            if name.trim().is_empty() {
                return Err((400, "missing preset name"));
            }
            Ok(Route::Command(Command::SwitchPreset(name.trim().to_string())))
        }
        _ => Err((404, "not found")),
    }
}

fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        (name == key).then(|| percent_decode(value))
    })
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                match (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push((high << 4) | low);
                        index += 3;
                    }
                    _ => {
                        out.push(bytes[index]);
                        index += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn json_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch.is_control() => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out
}

fn error_json(message: &str) -> String {
    format!(r#"{{"ok":false,"error":"{}"}}"#, json_escape(message))
}

fn status_text(status: u16) -> &'static str {
    match status {
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        503 => "Service Unavailable",
        _ => "OK",
    }
}

fn respond_empty(stream: &mut TcpStream, status: u16, text: &str) {
    let response = format!(
        "HTTP/1.1 {status} {text}\r\nContent-Length: 0\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn respond_text(stream: &mut TcpStream, status: u16, text: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} {text}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn respond_json(stream: &mut TcpStream, status: u16, text: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status} {text}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

const HELP: &str = "\
KeyOverlay local control API

GET  /state
POST /show
POST /hide
POST /toggle
POST /next-preset
POST /preset?name=<preset.toml>
POST /reset-counters
POST /click-through/toggle
POST /always-on-top/toggle
";

pub struct StateSnapshot<'a> {
    pub overlay_visible: bool,
    pub overlay_shown: bool,
    pub preset: &'a str,
    pub preset_dirty: bool,
    pub click_through: bool,
    pub always_on_top: bool,
    pub auto_show_process: bool,
    pub target_process: &'a str,
    pub process_matched: bool,
    pub total_presses: u64,
    pub kps: u32,
}

impl StateSnapshot<'_> {
    pub fn to_json(&self) -> String {
        format!(
            "{{\"ok\":true,\"overlay_visible\":{},\"overlay_shown\":{},\"preset\":\"{}\",\"preset_dirty\":{},\"click_through\":{},\"always_on_top\":{},\"auto_show_process\":{},\"target_process\":\"{}\",\"process_matched\":{},\"total_presses\":{},\"kps\":{}}}",
            self.overlay_visible,
            self.overlay_shown,
            json_escape(self.preset),
            self.preset_dirty,
            self.click_through,
            self.always_on_top,
            self.auto_show_process,
            json_escape(self.target_process),
            self.process_matched,
            self.total_presses,
            self.kps
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_get_state_and_post_commands() {
        assert_eq!(route("GET", "/state"), Ok(Route::Command(Command::State)));
        assert_eq!(route("GET", "/"), Ok(Route::Help));
        assert_eq!(route("POST", "/hide"), Ok(Route::Command(Command::Hide)));
        assert_eq!(route("POST", "/toggle"), Ok(Route::Command(Command::Toggle)));
        assert_eq!(
            route("POST", "/preset?name=mania%20four.toml"),
            Ok(Route::Command(Command::SwitchPreset("mania four.toml".into())))
        );
        assert_eq!(route("OPTIONS", "/state"), Ok(Route::Options));
        assert!(route("POST", "/state").is_err());
        assert_eq!(route("GET", "/toggle"), Err((405, "method not allowed")));
        assert!(route("POST", "/preset").is_err());
        assert!(route("POST", "/unknown").is_err());
    }

    #[test]
    fn percent_decoding_and_json_escaping() {
        assert_eq!(percent_decode("a%2Bb+c%21"), "a+b c!");
        assert_eq!(json_escape("a\"b\\c\n"), "a\\\"b\\\\c\\n");
    }

    #[test]
    fn server_forwards_requests_and_returns_reply() {
        let mut controller = Controller::new();
        controller.sync(true, 0).unwrap();
        let port = controller.bound_port().unwrap();
        let client = thread::spawn(move || {
            let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            stream
                .write_all(b"GET /state HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        });
        let mut request = None;
        for _ in 0..100 {
            if let Some(found) = controller.try_recv() {
                request = Some(found);
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        let request = request.expect("server forwarded request");
        assert_eq!(request.command, Command::State);
        request
            .reply
            .send(Ok(r#"{"ok":true}"#.to_string()))
            .unwrap();
        let response = client.join().unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        assert!(response.ends_with(r#"{"ok":true}"#), "{response}");
        controller.stop();
    }
}
