//! A converter that speaks as gbs-control's source says, for tests: its web
//! server, its web socket, and a loop that carries out one kept command at a
//! time, so that a second one sent too early takes the first one's place.
//! The end-to-end test of the consoles includes this file too.

use axum::extract::{RawQuery, State};
use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures::{SinkExt, StreamExt};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

/// How often the state is sent, where the device takes about a second.
const EVERY: Duration = Duration::from_millis(60);

/// What the device holds, and how it is told to misbehave.
#[derive(Debug, Clone)]
pub struct Device {
    /// The slot chosen.
    pub slot: char,
    /// The output it reports: `5` for 1080 lines, `9` a slot's own, `0` none.
    pub output: char,
    /// Scan lines, line filter, peaking and step response, in that order.
    pub options: [bool; 4],
    /// Every request, in order, as path and query.
    pub asked: Vec<String>,
    /// A request answered with 500, this many times.
    pub fails: Option<(&'static str, usize)>,
    /// Every request but the socket is answered with a redirect.
    pub redirects: bool,
    /// The options the slots were saved with.
    pub saved: [bool; 4],
    kept: Option<(char, char)>,
}

impl Device {
    fn state(&self) -> String {
        let bit = |place: usize, shift: u8| u8::from(self.options[place]) << shift;
        let first = b'@' | bit(0, 1) | bit(1, 2) | bit(2, 3);
        let second = b'@' | bit(3, 4);
        format!(
            "#{}{}{}{}@",
            self.output,
            self.slot,
            char::from(first),
            char::from(second)
        )
    }

    /// One turn of the firmware's `loop`.
    fn turn(&mut self) {
        let on = self.output != '0';
        match self.kept.take() {
            Some(('u', '3')) if on => self.output = '9',
            Some(('u', '7')) => self.options[0] = !self.options[0],
            Some(('u', 'm')) => self.options[1] = !self.options[1],
            Some(('s', 'f')) => self.options[2] = !self.options[2],
            Some(('s', 'V')) => self.options[3] = !self.options[3],
            Some(('s', 'K')) if on => self.output = '8',
            Some(('u', key)) if on => {
                let known = [
                    ('f', '1'),
                    ('p', '2'),
                    ('g', '3'),
                    ('h', '4'),
                    ('s', '5'),
                    ('L', '6'),
                ];
                if let Some((_, output)) = known.iter().find(|(known, _)| *known == key) {
                    self.output = *output;
                }
            }
            _ => {}
        }
    }
}

/// The device, and where it answers.
pub struct StandIn {
    /// What it holds.
    pub device: Arc<Mutex<Device>>,
    /// The port of its web server.
    pub port: u16,
    /// The port of its web socket.
    pub socket: u16,
}

impl StandIn {
    /// A device with slot A chosen, drawing 1080 lines, only its line filter
    /// on.
    pub async fn start() -> StandIn {
        let device = Arc::new(Mutex::new(Device {
            slot: 'A',
            output: '5',
            options: [false, true, false, false],
            asked: Vec::new(),
            fails: None,
            redirects: false,
            saved: [true, false, true, true],
            kept: None,
        }));
        let app = Router::new()
            .route("/slot/set", get(answer))
            .route("/uc", get(answer))
            .route("/sc", get(answer))
            .route("/gbs/restore-filters", get(answer))
            .with_state(device.clone());
        let pages = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let sockets = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = pages.local_addr().unwrap().port();
        let socket = sockets.local_addr().unwrap().port();
        tokio::spawn(async move {
            let _ = axum::serve(pages, app).await;
        });
        let (states, _) = tokio::sync::broadcast::channel::<String>(64);
        let sent = states.clone();
        let looped = device.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(EVERY).await;
                let state = {
                    let mut device = looped.lock().unwrap();
                    device.turn();
                    device.state()
                };
                let _ = sent.send(state);
            }
        });
        tokio::spawn(async move {
            while let Ok((stream, _)) = sockets.accept().await {
                let mut states = states.subscribe();
                tokio::spawn(async move {
                    let Ok(mut socket) = tokio_tungstenite::accept_async(stream).await else {
                        return;
                    };
                    // The firmware's log goes over the same socket.
                    let _ = socket.send(Message::text("# log\r\n")).await;
                    loop {
                        tokio::select! {
                            state = states.recv() => {
                                let Ok(state) = state else { return };
                                if socket.send(Message::text(state)).await.is_err() {
                                    return;
                                }
                            }
                            read = socket.next() => {
                                if !matches!(read, Some(Ok(_))) {
                                    return;
                                }
                            }
                        }
                    }
                });
            }
        });
        StandIn {
            device,
            port,
            socket,
        }
    }

    /// The requests so far, forgotten here.
    pub fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.device.lock().unwrap().asked)
    }
}

async fn answer(
    State(device): State<Arc<Mutex<Device>>>,
    uri: Uri,
    RawQuery(query): RawQuery,
) -> Response {
    let mut device = device.lock().unwrap();
    device.asked.push(uri.to_string());
    if device.redirects {
        return (StatusCode::FOUND, [(header::LOCATION, "/elsewhere")]).into_response();
    }
    if let Some((path, times)) = device.fails.filter(|(path, _)| uri == *path) {
        device.fails = (times > 1).then_some((path, times - 1));
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let first = query.as_deref().and_then(|query| query.chars().next());
    match uri.path() {
        "/uc" => device.kept = first.map(|key| ('u', key)),
        "/sc" => device.kept = first.map(|key| ('s', key)),
        "/slot/set" => {
            let slot = query
                .as_deref()
                .and_then(|query| query.strip_prefix("slot="));
            if let Some(slot) = slot.and_then(|slot| slot.chars().next()) {
                device.slot = slot;
            }
            return "true".into_response();
        }
        _ => {
            device.options = device.saved;
            return "true".into_response();
        }
    }
    StatusCode::OK.into_response()
}
