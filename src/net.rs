//! The connection to the party's server: JSON lines over TCP, encrypted when the server can. Reconnects by itself.

use serde_json::{Map, Value};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::timeout;

#[derive(Debug)]
pub enum NetEvent {
    /// Say hello now.
    Open { encrypted: bool },
    Message(Map<String, Value>),
    /// The connection broke; it is being tried again.
    Lost(String),
    /// It makes no sense to try again.
    Refused(String),
}

/// Closes when dropped.
pub struct Connection(UnboundedSender<String>);

impl Connection {
    pub fn open(host: String, port: u16, has_password: bool, notify: impl Fn(NetEvent) + Send + 'static) -> Connection {
        let (sender, mut lines) = unbounded_channel();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            let Ok(runtime) = runtime else { return notify(NetEvent::Refused("Windows could not open a connection.".into())) };
            runtime.block_on(async {
                while !lines.is_closed() {
                    match talk(&host, port, has_password, &mut lines, &notify).await {
                        Ok(()) => return,
                        Err(Trouble::Final(text)) => return notify(NetEvent::Refused(text)),
                        Err(Trouble::Retry(text)) => notify(NetEvent::Lost(text)),
                    }
                    // Lines for the broken connection mean nothing to the next one.
                    let wait = tokio::time::sleep(Duration::from_secs(3));
                    tokio::pin!(wait);
                    loop {
                        tokio::select! { () = &mut wait => break, line = lines.recv() => if line.is_none() { return } }
                    }
                }
            });
        });
        Connection(sender)
    }

    pub fn send(&self, message: &Value) { let _ = self.0.send(message.to_string()); }
}

enum Trouble { Retry(String), Final(String) }

impl From<std::io::Error> for Trouble {
    fn from(error: std::io::Error) -> Self { Trouble::Retry(error.to_string()) }
}

/// Ok: we hung up.
async fn talk(host: &str, port: u16, has_password: bool, lines: &mut UnboundedReceiver<String>, notify: &impl Fn(NetEvent)) -> Result<(), Trouble> {
    let slow = |_| Trouble::Retry("The server does not answer.".into());
    let mut stream = timeout(Duration::from_secs(10), TcpStream::connect((host, port))).await.map_err(slow)??;
    stream.set_nodelay(true)?;
    stream.write_all(b"{\"TLS\": {\"startTLS\": \"send\"}}\r\n").await?;
    // Byte by byte: nothing after this line may be swallowed before encryption starts.
    let mut answer = vec![];
    while answer.last() != Some(&b'\n') && answer.len() < 4096 {
        answer.push(timeout(Duration::from_secs(10), stream.read_u8()).await.map_err(slow)??);
    }
    if String::from_utf8_lossy(&answer).contains("\"true\"") {
        let tls = tokio_native_tls::native_tls::TlsConnector::new().map_err(|e| Trouble::Retry(e.to_string()))?;
        let secure = timeout(Duration::from_secs(10), tokio_native_tls::TlsConnector::from(tls).connect(host, stream)).await.map_err(slow)?;
        chat(secure.map_err(|e| Trouble::Retry(e.to_string()))?, true, lines, notify).await
    } else if has_password {
        // Also stops someone on the network from switching encryption off to read it.
        Err(Trouble::Final("This server has no encryption, so your password was not sent.".into()))
    } else {
        chat(stream, false, lines, notify).await
    }
}

async fn chat(stream: impl AsyncRead + AsyncWrite, encrypted: bool, lines: &mut UnboundedReceiver<String>, notify: &impl Fn(NetEvent)) -> Result<(), Trouble> {
    let (input, mut output) = tokio::io::split(stream);
    while lines.try_recv().is_ok() {}
    notify(NetEvent::Open { encrypted });
    let read = async {
        let mut input = BufReader::new(input);
        loop {
            let mut line = vec![];
            // The server speaks every second, so silence means a dead connection.
            let wait = timeout(Duration::from_secs(10), (&mut input).take(1 << 20).read_until(b'\n', &mut line)).await;
            if wait.map_err(|_| Trouble::Retry("The server went silent.".into()))?? == 0 {
                return Err(Trouble::Retry("The server closed the connection.".into()));
            }
            if line.trim_ascii().is_empty() {
                continue;
            }
            match serde_json::from_slice(&line) {
                Ok(message) => notify(NetEvent::Message(message)),
                Err(_) => return Err(Trouble::Final("That server does not speak the Syncplay protocol.".into())),
            }
        }
    };
    let write = async {
        while let Some(line) = lines.recv().await {
            output.write_all(format!("{line}\r\n").as_bytes()).await?;
            output.flush().await?;
        }
        Ok(())
    };
    tokio::select! { result = read => result, result = write => result }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, Write};
    use std::sync::mpsc::channel;

    /// A server without encryption that sends `script` to each connection, then hangs up.
    fn serve(script: &'static str) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut input = std::io::BufReader::new(stream.try_clone().unwrap());
            input.read_line(&mut String::new()).unwrap();
            stream.write_all(b"{\"TLS\": {\"startTLS\": \"false\"}}\r\n").unwrap();
            let mut hello = String::new();
            let _ = input.read_line(&mut hello);
            let _ = stream.write_all(script.replace("HELLO", hello.trim()).as_bytes());
        });
        port
    }

    #[test]
    fn talks_and_reconnects() {
        let (events, seen) = channel();
        let connection = Connection::open("127.0.0.1".into(), serve("\r\nHELLO\r\n"), false, move |e| { let _ = events.send(e); });
        for round in 0..2 {
            assert!(matches!(seen.recv_timeout(Duration::from_secs(9)).unwrap(), NetEvent::Open { encrypted: false }));
            connection.send(&serde_json::json!({ "n": round }));
            let NetEvent::Message(message) = seen.recv().unwrap() else { panic!() };
            assert_eq!(message["n"], round);
            assert!(matches!(seen.recv().unwrap(), NetEvent::Lost(_)));
            connection.send(&"stale".into());
        }
        drop(connection);
        assert!(seen.recv_timeout(Duration::from_secs(9)).is_err(), "it stops when dropped");
    }

    /// cargo test -- --ignored: only shakes hands, no name or room is sent.
    #[test]
    #[ignore = "needs the internet"]
    fn public_server_is_encrypted() {
        let (events, seen) = channel();
        let _connection = Connection::open("syncplay.pl".into(), 8999, true, move |e| { let _ = events.send(e); });
        let first = seen.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(matches!(first, NetEvent::Open { encrypted: true }), "{first:?}");
    }

    #[test]
    fn refuses() {
        let first = |port, password| {
            let (events, seen) = channel();
            let connection = Connection::open("127.0.0.1".into(), port, password, move |e| { let _ = events.send(e); });
            connection.send(&"x".into());
            loop {
                match seen.recv_timeout(Duration::from_secs(9)).unwrap() { NetEvent::Refused(text) => return text, NetEvent::Open { .. } if !password => connection.send(&"x".into()), other => panic!("{other:?}") }
            }
        };
        assert!(first(serve("HELLO\r\n"), true).contains("not sent"));
        assert!(first(serve("HTTP/1.1 400\r\n"), false).contains("Syncplay"));
    }
}
