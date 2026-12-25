// SPDX-License-Identifier: MPL-2.0

//! Whole invocations over the WebSocket transport, against a relay
//! and a stand-in for the browser app on real loopback sockets:
//! the relay's rules end to end, the client's `--ws` path, and the
//! screenshot the client writes for a browser app. Nothing is mocked
//! (TEST_CONVENTIONS §T10): the stand-in app is a `tungstenite` client
//! in a thread that speaks the protocol's frames, so what runs is the
//! real handshake, framing, deadlines and reads on both sides of the
//! relay.

use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};
use tungstenite::{Message, WebSocket};

use crate::bridge::{self, Role};
use crate::run::Env;
use crate::testing::{hello, invoke, invoke_env, ok, Outcome};
use crate::wire::{BRIDGE_ATTACHED, BRIDGE_DETACHED};
use crate::Exit;

/// A relay on a fresh loopback port, serving in a background thread
/// for the rest of the process.
struct Relay {
    address: std::net::SocketAddr,
    token: String,
}

impl Relay {
    fn start() -> Relay {
        let listener = bridge::bind("127.0.0.1:0").expect("loopback binds");
        let address = listener.local_addr().expect("bound");
        let token = "t3st-t0ken".to_string();
        let serving = token.clone();
        thread::spawn(move || bridge::serve(listener, serving));
        Relay { address, token }
    }

    fn url(&self, role: Role) -> String {
        bridge::url_for(self.address, role, &self.token)
    }

    /// `mandalactl --ws <controller url> <line>`.
    fn invoke(&self, line: &str) -> Outcome {
        invoke(&format!("--ws {} {line}", self.url(Role::Controller)), None, "")
    }
}

/// The browser app, as the relay sees it: a WebSocket client on the
/// app role that greets each attached controller and answers its
/// requests with `answer`'s frames.
struct FakeApp {
    seen: Arc<Mutex<Vec<Value>>>,
    attached: Arc<Mutex<u32>>,
}

impl FakeApp {
    fn connect(relay: &Relay, answer: impl Fn(&Value) -> Vec<Value> + Send + 'static) -> FakeApp {
        FakeApp::connect_greeting(relay, hello(), answer)
    }

    /// [`Self::connect`] greeting every controller with `greeting`.
    fn connect_greeting(
        relay: &Relay,
        greeting: Value,
        answer: impl Fn(&Value) -> Vec<Value> + Send + 'static,
    ) -> FakeApp {
        let (mut socket, _) = connect_until_up(&relay.url(Role::App));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let attached = Arc::new(Mutex::new(0));
        let (log, count) = (Arc::clone(&seen), Arc::clone(&attached));
        thread::spawn(move || loop {
            let text = match socket.read() {
                Ok(Message::Text(text)) => text.as_str().to_string(),
                Ok(Message::Close(_)) | Err(_) => return,
                Ok(_) => continue,
            };
            if text == BRIDGE_ATTACHED {
                *count.lock().expect("not poisoned") += 1;
                send(&mut socket, &greeting);
                continue;
            }
            if text == BRIDGE_DETACHED {
                continue;
            }
            let request: Value = serde_json::from_str(&text).expect("the client sends JSON");
            log.lock().expect("not poisoned").push(request.clone());
            for frame in answer(&request) {
                send(&mut socket, &frame);
            }
        });
        FakeApp { seen, attached }
    }

    fn requests(&self) -> Vec<Value> {
        self.seen.lock().expect("not poisoned").clone()
    }

    fn attachments(&self) -> u32 {
        *self.attached.lock().expect("not poisoned")
    }
}

fn send(socket: &mut WebSocket<TcpStream>, frame: &Value) {
    socket
        .send(Message::Text(frame.to_string().into()))
        .expect("the relay takes the frame");
}

/// Connect to the relay, retrying briefly: the listener thread may not
/// have reached `accept` yet.
fn connect_until_up(url: &str) -> (WebSocket<TcpStream>, tungstenite::handshake::client::Response) {
    let mut last = None;
    for _ in 0..50 {
        let (host, port) = url_host_port(url);
        if let Ok(stream) = TcpStream::connect((host.as_str(), port)) {
            match tungstenite::client(url, stream) {
                Ok(connected) => return connected,
                Err(e) => last = Some(format!("{e}")),
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("the relay never answered at {url}: {last:?}");
}

fn url_host_port(url: &str) -> (String, u16) {
    let rest = url.strip_prefix("ws://").expect("a ws url");
    let authority = rest.split('/').next().expect("an authority");
    let (host, port) = authority.rsplit_once(':').expect("host:port");
    (host.to_string(), port.parse().expect("a port"))
}

/// An app that answers everything `ok:true` with `result`.
fn app_always(relay: &Relay, result: Value) -> FakeApp {
    FakeApp::connect(relay, move |request| vec![ok(&request["id"], result.clone())])
}

/// Wait until the relay has told the app it is attached `n` times.
fn wait_attachments(app: &FakeApp, n: u32) {
    for _ in 0..100 {
        if app.attachments() >= n {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
    panic!("the app was attached {} times, not {n}", app.attachments());
}

// ---- the relay's rules, end to end -----------------------------------------

#[test]
fn test_a_command_crosses_the_relay_and_its_reply_comes_back() {
    let relay = Relay::start();
    let app = app_always(&relay, json!({"now_ms": 12.5}));
    let outcome = relay.invoke("ping");
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert_eq!(outcome.out, "now_ms: 12.5\n");
    assert_eq!(app.requests(), vec![json!({"id": 1, "cmd": "ping"})]);
    assert_eq!(app.attachments(), 1, "one controller, one greeting");
}

#[test]
fn test_each_invocation_is_a_fresh_controller_greeted_afresh() {
    let relay = Relay::start();
    let app = app_always(&relay, json!({}));
    for _ in 0..3 {
        let outcome = relay.invoke("ping");
        assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    }
    wait_attachments(&app, 3);
    assert_eq!(app.requests().len(), 3);
}

/// The protocol check holds over `--ws` as over `--ipc`: a page that
/// speaks protocol 1 is refused with exit 2 and nothing is sent to it.
#[test]
fn test_a_protocol_1_page_is_refused_over_ws() {
    let relay = Relay::start();
    let greeting = json!({"event": "hello", "data": {"protocol": 1, "app": "mandala", "version": "0.0.9", "pid": null, "map": null}});
    let app = FakeApp::connect_greeting(&relay, greeting, |request| vec![ok(&request["id"], json!({}))]);
    let outcome = relay.invoke("ping");
    assert_eq!(outcome.exit, Exit::TransportError, "{}", outcome.err);
    assert!(outcome.err.contains("protocol 1"), "{}", outcome.err);
    assert!(app.requests().is_empty());
}

/// A page's protocol-2 events cross the relay to the subscribed client,
/// each printed as its class and data.
#[test]
fn test_a_pages_presentation_events_reach_a_subscriber_over_ws() {
    let relay = Relay::start();
    let _app = FakeApp::connect(&relay, |request| {
        vec![
            ok(&request["id"], json!({"subscribed": ["presentation_started"]})),
            json!({"event": "presentation_started", "data": {"instances": [], "presentation_epoch": 1, "revision": 1}}),
        ]
    });
    let outcome = relay.invoke("events.subscribe presentation_started --count 1");
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert!(
        outcome
            .out
            .ends_with("presentation_started {\"instances\":[],\"presentation_epoch\":1,\"revision\":1}\n"),
        "{}",
        outcome.out
    );
}

#[test]
fn test_a_controller_before_the_page_is_refused_with_the_remedy() {
    let relay = Relay::start();
    let outcome = relay.invoke("ping");
    assert_eq!(outcome.exit, Exit::TransportError, "{}", outcome.err);
    assert!(
        outcome.err.contains("no_app") && outcome.err.contains("?ipc="),
        "{}",
        outcome.err
    );
    assert_eq!(outcome.out, "");
}

#[test]
fn test_a_wrong_token_is_refused_at_the_handshake() {
    let relay = Relay::start();
    let _app = app_always(&relay, json!({}));
    let wrong = format!("ws://{}/controller/not-the-token", relay.address);
    let outcome = invoke(&format!("--ws {wrong} ping"), None, "");
    assert_eq!(outcome.exit, Exit::TransportError, "{}", outcome.err);
    assert!(
        outcome.err.contains("refused the WebSocket handshake") && outcome.err.contains("403"),
        "{}",
        outcome.err
    );
}

#[test]
fn test_a_second_controller_is_busy_while_the_first_holds_the_slot() {
    let relay = Relay::start();
    let _app = app_always(&relay, json!({}));
    // The first controller: a raw tungstenite client that stays attached.
    let (mut held, _) = connect_until_up(&relay.url(Role::Controller));
    let greeting = held.read().expect("the greeting");
    assert!(
        matches!(greeting, Message::Text(ref t) if t.as_str().contains("\"hello\"")),
        "{greeting:?}"
    );
    let outcome = invoke(
        &format!("--ws {} --timeout 1 ping", relay.url(Role::Controller)),
        None,
        "",
    );
    assert_eq!(outcome.exit, Exit::TransportError, "{}", outcome.err);
    assert!(
        outcome.err.contains("busy") && outcome.err.contains("another client"),
        "{}",
        outcome.err
    );
    held.close(None).expect("closes");
}

#[test]
fn test_the_page_leaving_shuts_its_controller_down() {
    let relay = Relay::start();
    // An app that greets and then drops its socket on the first request.
    let (mut socket, _) = connect_until_up(&relay.url(Role::App));
    thread::spawn(move || loop {
        match socket.read() {
            Ok(Message::Text(text)) if text.as_str() == BRIDGE_ATTACHED => send(&mut socket, &hello()),
            Ok(Message::Text(_)) => {
                drop(socket);
                return;
            }
            Ok(Message::Close(_)) | Err(_) => return,
            Ok(_) => {}
        }
    });
    let outcome = relay.invoke("ping");
    assert_eq!(outcome.exit, Exit::Unconfirmed, "{}", outcome.err);
    assert!(outcome.err.contains("shutting down"), "{}", outcome.err);
}

#[test]
fn test_a_second_page_is_closed_and_the_first_keeps_serving() {
    let relay = Relay::start();
    // The relay admits a role inside its handshake, before the `101`
    // (`bridge::connection`), so the first page is counted the moment
    // its handshake returns and the second page, connecting right
    // after, is the second.
    let app = app_always(&relay, json!({"first": true}));
    let (mut second, _) = connect_until_up(&relay.url(Role::App));
    let _ = second.get_ref().set_read_timeout(Some(Duration::from_secs(5)));
    // A close, not a read that merely timed out: a second page the relay
    // had taken for the app would sit there unanswered, and a timeout
    // must not pass for its eviction.
    let closed = match second.read() {
        Ok(Message::Close(_)) => true,
        Err(tungstenite::Error::Io(e)) => !matches!(
            e.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
        Err(_) => true,
        Ok(_) => false,
    };
    assert!(closed, "the second page is closed at once");
    let outcome = relay.invoke("ping");
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert_eq!(outcome.out, "first: true\n");
    assert_eq!(app.requests().len(), 1);
}

// ---- the client's --ws path ------------------------------------------------

#[test]
fn test_the_ws_variable_names_the_relay_when_no_flag_does_and_two_variables_are_refused() {
    let relay = Relay::start();
    let _app = app_always(&relay, json!({}));
    let url = relay.url(Role::Controller);
    let outcome = invoke_env(
        "ping",
        Env {
            ipc: None,
            ws: Some(&url),
        },
        "",
    );
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    let both = invoke_env(
        "ping",
        Env {
            ipc: Some("/nonexistent.sock"),
            ws: Some(&url),
        },
        "",
    );
    assert_eq!(both.exit, Exit::UsageError, "{}", both.err);
    assert!(
        both.err.contains("MANDALA_IPC") && both.err.contains("MANDALA_WS"),
        "{}",
        both.err
    );
    let flagged = invoke_env(
        &format!("--ws {url} ping"),
        Env {
            ipc: Some("/nonexistent.sock"),
            ws: Some("ws://127.0.0.1:1/controller/x"),
        },
        "",
    );
    assert_eq!(flagged.exit, Exit::Success, "a flag settles it: {}", flagged.err);
}

#[test]
fn test_no_relay_at_the_url_says_so_and_how_to_start_one() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let address = listener.local_addr().expect("bound");
    drop(listener);
    let outcome = invoke(&format!("--ws ws://{address}/controller/t ping"), None, "");
    assert_eq!(outcome.exit, Exit::TransportError, "{}", outcome.err);
    assert!(
        outcome.err.contains("nothing is listening") && outcome.err.contains("mandalactl bridge"),
        "{}",
        outcome.err
    );
}

#[test]
fn test_a_silent_app_behind_the_relay_times_out_without_hanging() {
    let relay = Relay::start();
    let _app = FakeApp::connect(&relay, |_| vec![]);
    let started = std::time::Instant::now();
    let outcome = invoke(
        &format!("--ws {} --timeout 0.5 ping", relay.url(Role::Controller)),
        None,
        "",
    );
    assert_eq!(outcome.exit, Exit::Unconfirmed, "{}", outcome.err);
    assert!(
        outcome.err.contains("no reply to `ping` within 0.5 s"),
        "{}",
        outcome.err
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn test_typed_arguments_and_raw_frames_reach_the_page_as_over_the_socket() {
    let relay = Relay::start();
    let app = app_always(&relay, json!({}));
    assert_eq!(
        relay.invoke("scene.hit_test 412 96 space=surface").exit,
        Exit::Success
    );
    assert_eq!(
        relay.invoke("raw '{\"cmd\":\"ping\",\"id\":\"r\"}'").exit,
        Exit::Success
    );
    assert_eq!(
        app.requests(),
        vec![
            json!({"id": 1, "cmd": "scene.hit_test", "x": 412, "y": 96, "space": "surface"}),
            json!({"id": "r", "cmd": "ping"}),
        ]
    );
}

// ---- the screenshot the client writes --------------------------------------

/// A one-pixel PNG, as a browser's `toDataURL` would carry it.
const PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn screenshot_app(relay: &Relay, with_sidecar: bool) -> FakeApp {
    screenshot_app_then(relay, with_sidecar, || {})
}

/// [`screenshot_app`], running `first` when a request arrives, before
/// it answers: what happens on the client's disk during the capture.
fn screenshot_app_then(relay: &Relay, with_sidecar: bool, first: impl Fn() + Send + 'static) -> FakeApp {
    FakeApp::connect(relay, move |request| {
        first();
        let mut result = json!({
            "rendered": true, "width": 1, "height": 1, "scale": 1.0,
            "camera": {"center_x": 0.0, "center_y": 0.0, "zoom": 1.0}, "settled": true,
            "png_base64": PNG_BASE64,
        });
        if with_sidecar {
            result["sidecar"] = json!({"protocol": 2, "nodes": []});
        }
        vec![ok(&request["id"], result)]
    })
}

#[test]
fn test_a_screenshot_over_ws_is_written_by_the_client_with_its_sidecar_and_reported_as_files() {
    let relay = Relay::start();
    let app = screenshot_app(&relay, true);
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("shot.png");
    let outcome = relay.invoke(&format!("capture.screenshot {}", path.display()));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    let png = std::fs::read(&path).expect("the PNG was written");
    assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']);
    let sidecar_path = dir.path().join("shot.png.geometry.json");
    let sidecar: Value =
        serde_json::from_slice(&std::fs::read(&sidecar_path).expect("the sidecar")).expect("JSON");
    assert_eq!(sidecar, json!({"protocol": 2, "nodes": []}));
    assert!(
        outcome
            .out
            .contains(&format!("path: {:?}\n", path.to_string_lossy())),
        "{}",
        outcome.out
    );
    assert!(
        outcome
            .out
            .contains(&format!("sidecar_path: {:?}\n", sidecar_path.to_string_lossy())),
        "{}",
        outcome.out
    );
    assert!(
        !outcome.out.contains("png_base64"),
        "the image is not printed: {}",
        outcome.out
    );
    // The file parameters never reached the page; the rest did.
    assert_eq!(
        app.requests(),
        vec![json!({"id": 1, "cmd": "capture.screenshot"})]
    );
}

#[test]
fn test_a_screenshot_over_ws_with_json_prints_the_rewritten_envelope() {
    let relay = Relay::start();
    let _app = screenshot_app(&relay, false);
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("shot.png");
    let outcome = relay.invoke(&format!(
        "--json capture.screenshot {} sidecar=false",
        path.display()
    ));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    let frame: Value = serde_json::from_str(outcome.out.trim()).expect("one JSON line");
    assert_eq!(frame["result"]["path"], json!(path.to_string_lossy()));
    assert!(frame["result"].get("png_base64").is_none());
    assert!(
        frame["result"].get("sidecar_path").is_none(),
        "no sidecar was returned"
    );
    assert!(!dir.path().join("shot.png.geometry.json").exists());
}

#[test]
fn test_a_screenshot_over_ws_needs_a_path_and_refuses_a_file_in_the_way() {
    let relay = Relay::start();
    let app = screenshot_app(&relay, true);
    let outcome = relay.invoke("capture.screenshot");
    assert_eq!(outcome.exit, Exit::UsageError, "{}", outcome.err);
    assert!(outcome.err.contains("needs a path"), "{}", outcome.err);
    assert!(app.requests().is_empty(), "nothing was sent");
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("taken.png");
    std::fs::write(&path, b"old").expect("writes");
    let outcome = relay.invoke(&format!("capture.screenshot {}", path.display()));
    assert_eq!(outcome.exit, Exit::CommandError, "{}", outcome.err);
    assert!(
        outcome.err.contains("exists; pass overwrite=true") && outcome.err.contains("nothing was sent"),
        "{}",
        outcome.err
    );
    assert_eq!(std::fs::read(&path).expect("kept"), b"old");
    assert!(app.requests().is_empty(), "a doomed write asks for no capture");
    let outcome = relay.invoke(&format!("capture.screenshot {} overwrite=true", path.display()));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert_ne!(std::fs::read(&path).expect("replaced"), b"old");
    assert_eq!(app.requests().len(), 1, "overwrite stayed on the client's side");
}

/// **A sidecar in the way refuses the capture before it is asked for,
/// and leaves no orphan PNG** (ruling B38.1, addendum §5): with only
/// `<path>.geometry.json` there and no `overwrite`, nothing is sent,
/// nothing is written at `path`, and the sidecar is kept.
///
/// Control: without the look `invoke` takes before it connects, the
/// capture is requested (the look at the write still refuses it, so no
/// PNG is written either way); without either look the PNG is written
/// and only then is the sidecar refused.
#[test]
fn test_a_sidecar_in_the_way_sends_nothing_and_leaves_no_orphan_png() {
    let relay = Relay::start();
    let app = screenshot_app(&relay, true);
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("shot.png");
    let sidecar = dir.path().join("shot.png.geometry.json");
    std::fs::write(&sidecar, b"theirs").expect("writes");
    let outcome = relay.invoke(&format!("capture.screenshot {}", path.display()));
    assert_eq!(outcome.exit, Exit::CommandError, "{}", outcome.err);
    assert!(
        outcome.err.contains(&format!(
            "`{}` exists; pass overwrite=true to replace it (nothing was sent)",
            sidecar.display()
        )),
        "{}",
        outcome.err
    );
    assert!(!path.exists(), "no orphan PNG");
    assert_eq!(std::fs::read(&sidecar).expect("kept"), b"theirs");
    assert!(app.requests().is_empty(), "the capture was not asked for");
}

/// **A sidecar that is not asked for is not in the way**: with
/// `sidecar=false` no sidecar will be written, so an existing
/// `<path>.geometry.json` neither refuses the capture nor is touched,
/// as on a native app, which looks at the sidecar's path only when it
/// will write one.
///
/// Control: a look before the capture that takes in the sidecar's path
/// whatever was asked for refuses this capture.
#[test]
fn test_a_sidecar_not_asked_for_is_not_in_the_way() {
    let relay = Relay::start();
    let _app = screenshot_app(&relay, false);
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("shot.png");
    let sidecar = dir.path().join("shot.png.geometry.json");
    std::fs::write(&sidecar, b"theirs").expect("writes");
    let outcome = relay.invoke(&format!("capture.screenshot {} sidecar=false", path.display()));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert!(std::fs::read(&path).expect("written").starts_with(b"\x89PNG"));
    assert_eq!(std::fs::read(&sidecar).expect("kept"), b"theirs");
}

/// **A file that appears during the capture is refused at the write,
/// and nothing is written beside it**: the look before the capture
/// passed, the app was asked, and while it answered a file appeared at
/// the PNG's path, or at the sidecar's. The write refuses it, saying
/// the capture may be repeated, keeps it, and leaves nothing else — in
/// the sidecar's case no orphan PNG.
///
/// Controls: a write that resolves its files without looking at them
/// again writes the PNG before the sidecar is refused; `refused`
/// without its hint fails the message.
#[test]
fn test_a_file_that_appears_during_the_capture_is_refused_at_the_write() {
    for appears in ["shot.png", "shot.png.geometry.json"] {
        let relay = Relay::start();
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("shot.png");
        let appeared = dir.path().join(appears);
        let plant = appeared.clone();
        let app = screenshot_app_then(&relay, true, move || {
            std::fs::write(&plant, b"appeared").expect("writes");
        });
        let outcome = relay.invoke(&format!("capture.screenshot {}", path.display()));
        assert_eq!(outcome.exit, Exit::CommandError, "{appears}: {}", outcome.err);
        assert_eq!(
            app.requests().len(),
            1,
            "{appears}: precondition: the look before the capture passed, and the capture was asked for"
        );
        assert!(
            outcome.err.contains(&format!(
                "`{}` exists; pass overwrite=true to replace it (the capture succeeded and may be repeated)",
                appeared.display()
            )),
            "{appears}: {}",
            outcome.err
        );
        assert_eq!(std::fs::read(&appeared).expect("kept"), b"appeared", "{appears}");
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("readable")
            .map(|entry| {
                entry
                    .expect("an entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec![appears.to_string()],
            "{appears}: nothing else was written"
        );
    }
}

/// **The sidecar follows the name typed** (ruling B38.1, addendum §2):
/// through `link.png`, a link to `elsewhere/real.png`, the image is
/// written to `real.png` and the sidecar beside the link, as
/// `link.png.geometry.json`; nothing is written beside the real file,
/// and the output reports both names as typed, never the real file's.
///
/// Controls: deriving the sidecar from the resolved path writes
/// `real.png.geometry.json` beside the real file instead; an output
/// whose `path` is the resolved file, or whose `sidecar_path` is,
/// fails the output's lines.
#[cfg(unix)]
#[test]
fn test_a_screenshots_sidecar_follows_the_name_typed() {
    let relay = Relay::start();
    let _app = screenshot_app(&relay, true);
    let dir = tempfile::tempdir().expect("a directory");
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).expect("a directory");
    let real = elsewhere.join("real.png");
    std::fs::write(&real, b"old").expect("writes");
    let link = dir.path().join("link.png");
    std::os::unix::fs::symlink(&real, &link).expect("symlinks");
    let outcome = relay.invoke(&format!("capture.screenshot {} overwrite=true", link.display()));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert!(std::fs::read(&real).expect("replaced").starts_with(b"\x89PNG"));
    let beside_link = dir.path().join("link.png.geometry.json");
    assert!(beside_link.is_file(), "the sidecar is beside the link typed");
    assert!(
        !elsewhere.join("real.png.geometry.json").exists(),
        "nothing is written beside the real file"
    );
    for (key, typed) in [("path", &link), ("sidecar_path", &beside_link)] {
        assert!(
            outcome
                .out
                .contains(&format!("{key}: {:?}\n", typed.to_string_lossy())),
            "the output reports `{key}` by the name typed: {}",
            outcome.out
        );
    }
    assert!(
        !outcome.out.contains("real.png"),
        "the output does not name the real file: {}",
        outcome.out
    );
}

/// **A link at the sidecar's name leads to the file written, too**
/// ("a symlink at either path", `format/ipc.md`): with `overwrite` the
/// sidecar goes to the file its name's link leads to, and the link
/// stays a link.
///
/// Control: a sidecar written at its name without resolving it is
/// refused as a symlink.
#[cfg(unix)]
#[test]
fn test_a_link_at_the_sidecars_name_is_written_through_with_overwrite() {
    let relay = Relay::start();
    let _app = screenshot_app(&relay, true);
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("shot.png");
    let kept = dir.path().join("kept.json");
    std::fs::write(&kept, b"old").expect("writes");
    let sidecar = dir.path().join("shot.png.geometry.json");
    std::os::unix::fs::symlink(&kept, &sidecar).expect("symlinks");
    let outcome = relay.invoke(&format!("capture.screenshot {} overwrite=true", path.display()));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    let written: Value = serde_json::from_slice(&std::fs::read(&kept).expect("replaced")).expect("JSON");
    assert_eq!(written, json!({"protocol": 2, "nodes": []}));
    assert_eq!(std::fs::read_link(&sidecar).expect("still a link"), kept);
}

/// **The screenshot is written by the guarded writer, which replaces
/// the name and never writes in place** (#357, scope item 2): `shot.png`
/// is a hard link to `other-name.png`; after a capture with `overwrite`
/// `shot.png` holds the image and `other-name.png` what it held. A
/// write in place would change the file both names share. A hard link
/// needs no privilege, so this runs on Windows too.
///
/// Control: `std::fs::write` at the resolved path, in place of
/// `guarded_file::publish`, writes the image into `other-name.png`.
#[test]
fn test_a_screenshot_over_ws_replaces_the_name_and_never_writes_in_place() {
    let relay = Relay::start();
    let _app = screenshot_app(&relay, false);
    let dir = tempfile::tempdir().expect("a directory");
    let other = dir.path().join("other-name.png");
    std::fs::write(&other, b"keep").expect("writes");
    let path = dir.path().join("shot.png");
    std::fs::hard_link(&other, &path).expect("hard links");
    let outcome = relay.invoke(&format!(
        "capture.screenshot {} overwrite=true sidecar=false",
        path.display()
    ));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert!(
        std::fs::read(&path).expect("written").starts_with(b"\x89PNG"),
        "precondition: the name typed holds the screenshot"
    );
    assert_eq!(
        std::fs::read(&other).expect("kept"),
        b"keep",
        "the file the name used to share is not written into"
    );
}

/// **A directory that is not there, or one where the image should be,
/// refuses the capture before it is asked for** (ruling B38.1, second
/// addendum §7): the look sees that `<dir>/missing/shot.png` has
/// nowhere to go and that `<dir>/folder.png` is a directory, each in
/// the writer's words; nothing is sent, and nothing is made or changed.
///
/// Control: a look that sees only an existing file sends both
/// captures, and the write then refuses them.
#[test]
fn test_a_directory_missing_or_in_the_way_sends_nothing() {
    let relay = Relay::start();
    let app = screenshot_app(&relay, true);
    let dir = tempfile::tempdir().expect("a directory");
    let nowhere = dir.path().join("missing").join("shot.png");
    let folder = dir.path().join("folder.png");
    std::fs::create_dir(&folder).expect("a directory");
    for (path, why) in [
        (
            &nowhere,
            format!("the parent directory of `{}` does not exist", nowhere.display()),
        ),
        (&folder, format!("`{}` is a directory", folder.display())),
    ] {
        for extra in ["", " overwrite=true"] {
            let outcome = relay.invoke(&format!("capture.screenshot {}{extra}", path.display()));
            assert_eq!(outcome.exit, Exit::CommandError, "{extra}: {}", outcome.err);
            assert!(
                outcome
                    .err
                    .contains(&format!("mandalactl: {why} (nothing was sent)")),
                "{extra}: {}",
                outcome.err
            );
        }
    }
    assert!(app.requests().is_empty(), "no capture was asked for");
    assert!(!dir.path().join("missing").exists(), "nothing was made");
    assert!(
        std::fs::read_dir(&folder)
            .expect("still a directory")
            .next()
            .is_none(),
        "nothing was written into the directory"
    );
}

/// The longest file name `dir` takes, in bytes: 255 on the common
/// filesystems, fewer on some (eCryptfs, about 143). Found by trying,
/// so a test that needs a name at the limit holds wherever it runs.
#[cfg(unix)]
fn longest_name(dir: &std::path::Path) -> usize {
    (1..=255)
        .rev()
        .find(|len| {
            let probe = dir.join("p".repeat(*len));
            let made = std::fs::write(&probe, b"").is_ok();
            let _ = std::fs::remove_file(&probe);
            made
        })
        .expect("a directory that takes a name")
}

/// **A name the filesystem cannot hold refuses the capture before it
/// is asked for** (ruling B38.1, third addendum §13, §14): an image
/// whose name is at the directory's limit has a sidecar name fourteen
/// bytes over it, and an image name over the limit is refused itself.
/// Either way the look says which name, nothing is sent, and nothing
/// is written. Unix only: the limit staged is a component's, and
/// Windows also limits the whole path.
///
/// Control: a look that reads "name too long" as "nothing there" sends
/// both captures; the first then writes its PNG before the sidecar
/// fails.
#[cfg(unix)]
#[test]
fn test_a_name_too_long_for_the_filesystem_sends_nothing() {
    let relay = Relay::start();
    let app = screenshot_app(&relay, true);
    let dir = tempfile::tempdir().expect("a directory");
    let limit = longest_name(dir.path());
    let at_the_limit = dir.path().join(format!("{}.png", "a".repeat(limit - 4)));
    let over_the_limit = dir.path().join(format!("{}.png", "b".repeat(limit)));
    let sidecar_of_the_first = dir
        .path()
        .join(format!("{}.png.geometry.json", "a".repeat(limit - 4)));
    for (path, named) in [
        (&at_the_limit, &sidecar_of_the_first),
        (&over_the_limit, &over_the_limit),
    ] {
        let outcome = relay.invoke(&format!("capture.screenshot {}", path.display()));
        assert_eq!(outcome.exit, Exit::CommandError, "{}", outcome.err);
        assert!(
            outcome.err.contains(&format!(
                "mandalactl: a name in `{}` is too long for this filesystem, or is not one it allows \
                 (nothing was sent)",
                named.display()
            )),
            "{}",
            outcome.err
        );
    }
    assert!(app.requests().is_empty(), "no capture was asked for");
    assert!(
        std::fs::read_dir(dir.path()).expect("readable").next().is_none(),
        "nothing was written"
    );
}

/// **A sidecar that fails after the image has landed says the image
/// was written, at the path typed** (ruling B38.1, second addendum §8,
/// third §14), in a native app's words for it, and does not offer a
/// repeat that the image now at `path` would refuse. Twice: the image
/// at a plain path, and through a link, where the message names the
/// link typed and not the file it leads to.
///
/// Staged end to end with no seam. The sidecar's name is a link to a
/// file in a directory that takes no new file, `/proc/version`: both
/// looks pass (the file is there, and `overwrite` is given), the image
/// is written, and the sidecar's temp file cannot be created beside
/// its real file. What follows the colon is the writer's refusal of
/// that, in the system's words (fourth addendum §17): the look has
/// seen `/proc`, so it is not said to be missing. Linux only: `/proc`
/// is what is staged.
///
/// Controls: a sidecar refusal said the way the image's is ends with
/// "(the capture succeeded and may be repeated)"; a message that names
/// the image's resolved file names `real.png`; a writer that reads
/// "not found" at the temp file's creation as a missing parent says
/// "the parent directory of `/proc/version` does not exist".
#[cfg(target_os = "linux")]
#[test]
fn test_a_sidecar_that_fails_after_the_image_says_the_image_was_written() {
    let takes_no_new_file = std::path::Path::new("/proc/version");
    assert!(
        takes_no_new_file.is_file(),
        "precondition: this Linux has /proc/version, a file in a directory that takes no new file"
    );
    for through_a_link in [false, true] {
        let relay = Relay::start();
        let app = screenshot_app(&relay, true);
        let dir = tempfile::tempdir().expect("a directory");
        let path = dir.path().join("shot.png");
        let image = match through_a_link {
            true => {
                let elsewhere = dir.path().join("elsewhere");
                std::fs::create_dir(&elsewhere).expect("a directory");
                let real = elsewhere.join("real.png");
                std::fs::write(&real, b"old").expect("writes");
                std::os::unix::fs::symlink(&real, &path).expect("symlinks");
                real
            }
            false => path.clone(),
        };
        let sidecar = dir.path().join("shot.png.geometry.json");
        std::os::unix::fs::symlink(takes_no_new_file, &sidecar).expect("symlinks");

        let outcome = relay.invoke(&format!("capture.screenshot {} overwrite=true", path.display()));
        assert_eq!(
            app.requests().len(),
            1,
            "link={through_a_link}: precondition: both looks passed and the capture was asked for: {}",
            outcome.err
        );
        assert!(
            std::fs::read(&image).expect("written").starts_with(b"\x89PNG"),
            "link={through_a_link}: precondition: the image landed"
        );
        assert_eq!(
            outcome.exit,
            Exit::CommandError,
            "link={through_a_link}: {}",
            outcome.err
        );
        assert!(
            outcome.err.contains(&format!(
                "mandalactl: the PNG was written to `{}`, but its sidecar was not: `{}` leads to \
                 `/proc/version`: could not create a temp file beside `/proc/version`: ",
                path.display(),
                sidecar.display()
            )),
            "link={through_a_link}: {}",
            outcome.err
        );
        assert!(
            !outcome.err.contains("does not exist"),
            "link={through_a_link}: a directory the look has seen is not called missing: {}",
            outcome.err
        );
        assert!(
            !outcome.err.contains("real.png"),
            "link={through_a_link}: the image is named as typed: {}",
            outcome.err
        );
        assert!(
            !outcome.err.contains("may be repeated"),
            "link={through_a_link}: no repeat is offered: {}",
            outcome.err
        );
        assert_eq!(
            std::fs::read_link(&sidecar).expect("still a link"),
            takes_no_new_file,
            "link={through_a_link}"
        );
    }
}

/// **A symlink at the path leads to the file written, and the
/// no-clobber rule is held to that file** (ruling B38.1 §6, as for
/// `maptool export`): the path is this command line's, so it is
/// resolved to its real file first. A dangling link is refused, with or
/// without `overwrite`, and nothing is created at its target; a link to
/// a file is refused without `overwrite`, and with it the file it leads
/// to is replaced while the link stays a link to it. The guarded writer
/// itself still never writes through a link (`guarded_file`'s tests).
///
/// Control: without the `real_file` step every link is refused as a
/// symlink, the dangling one included, and the target keeps `keep`
/// even with `overwrite`.
#[cfg(unix)]
#[test]
fn test_a_screenshot_over_ws_writes_through_a_link_only_with_overwrite() {
    let relay = Relay::start();
    let app = screenshot_app(&relay, true);
    let dir = tempfile::tempdir().expect("a directory");

    let dangling = dir.path().join("dangling.png");
    let nowhere = dir.path().join("nowhere.png");
    std::os::unix::fs::symlink(&nowhere, &dangling).expect("symlinks");
    for extra in ["", " overwrite=true"] {
        let outcome = relay.invoke(&format!("capture.screenshot {}{extra}", dangling.display()));
        assert_eq!(outcome.exit, Exit::CommandError, "{extra}: {}", outcome.err);
        assert!(outcome.err.contains("does not exist"), "{}", outcome.err);
        assert!(!nowhere.exists(), "{extra}: the link's target was not created");
    }

    let target = dir.path().join("precious.png");
    std::fs::write(&target, b"keep").expect("writes");
    let link = dir.path().join("link.png");
    std::os::unix::fs::symlink(&target, &link).expect("symlinks");
    let outcome = relay.invoke(&format!("capture.screenshot {}", link.display()));
    assert_eq!(outcome.exit, Exit::CommandError, "{}", outcome.err);
    assert!(
        outcome.err.contains(&format!("`{}` leads to", link.display()))
            && outcome.err.contains("which exists"),
        "the refusal names the link typed: {}",
        outcome.err
    );
    assert_eq!(std::fs::read(&target).expect("kept"), b"keep");

    let outcome = relay.invoke(&format!("capture.screenshot {} overwrite=true", link.display()));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert!(
        std::fs::read(&target).expect("replaced").starts_with(b"\x89PNG"),
        "the file the link leads to holds the screenshot"
    );
    assert_eq!(std::fs::read_link(&link).expect("still a link"), target);
    assert_eq!(
        app.requests().len(),
        1,
        "only the capture that could be written was asked for"
    );
}

#[test]
fn test_a_screenshot_the_page_did_not_render_writes_nothing() {
    let relay = Relay::start();
    let _app = FakeApp::connect(&relay, |request| {
        vec![ok(
            &request["id"],
            json!({"rendered": false, "skipped": "font_system_contended", "width": 1, "height": 1,
                   "scale": 1.0, "camera": {"center_x": 0.0, "center_y": 0.0, "zoom": 1.0}, "settled": true}),
        )]
    });
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("none.png");
    let outcome = relay.invoke(&format!("capture.screenshot {}", path.display()));
    assert_eq!(outcome.exit, Exit::Success, "{}", outcome.err);
    assert!(outcome.out.contains("rendered: false"), "{}", outcome.out);
    assert!(!path.exists());
}

#[test]
fn test_the_bridge_command_refuses_client_flags_and_bad_arguments_without_listening() {
    for line in [
        "bridge --ipc /s",
        "bridge --ws ws://h/controller/t",
        "bridge --wait-settled",
        "bridge port=1",
        "bridge 41816",
        "bridge token=",
    ] {
        let outcome = invoke(line, None, "");
        assert_eq!(outcome.exit, Exit::UsageError, "`{line}`: {}", outcome.err);
    }
}
