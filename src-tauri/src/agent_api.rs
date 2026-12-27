use super::{codex_bridge::Hook, AgentStatePayload, SharedCodexActivity};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

#[derive(Debug)]
enum Message {
    Hook(Hook),
    Agent(AgentStatePayload),
}

// Headers and body may arrive in separate TCP packets. Only accept local POSTs
// with an explicit length, never a page's cross-origin request.
fn parse(buf: &[u8]) -> Result<Option<Message>, &'static str> {
    let Some(split) = buf.windows(4).position(|b| b == b"\r\n\r\n") else {
        return Ok(None);
    };
    let mut lines = std::str::from_utf8(&buf[..split])
        .map_err(|_| "headers")?
        .split("\r\n");
    let mut request = lines.next().ok_or("request")?.split_whitespace();
    if request.next() != Some("POST") {
        return Err("method");
    }
    let path = request.next().ok_or("path")?;
    let mut length = None;
    let mut pet = false;
    for line in lines {
        let (key, value) = line.split_once(':').ok_or("header")?;
        match key.trim().to_ascii_lowercase().as_str() {
            "origin" | "transfer-encoding" => return Err("origin or encoding"),
            "content-length" if length.is_some() => return Err("duplicate length"),
            "content-length" => length = Some(value.trim().parse::<usize>().map_err(|_| "length")?),
            "x-dragon-pet" => pet = value.trim() == "1",
            _ => {}
        }
    }
    let length = length.ok_or("length")?;
    if length > 4096 {
        return Err("size");
    }
    let body = &buf[split + 4..];
    if body.len() < length {
        return Ok(None);
    }
    if body.len() != length {
        return Err("size");
    }
    if path == "/codex/v1" {
        let hook: Hook = serde_json::from_slice(body).map_err(|_| "hook JSON")?;
        if !pet || !hook.valid() {
            return Err("hook");
        }
        Ok(Some(Message::Hook(hook)))
    } else {
        let agent = serde_json::from_slice(body).map_err(|_| "agent JSON")?;
        Ok(Some(Message::Agent(agent)))
    }
}

async fn serve(
    mut stream: TcpStream,
    app: AppHandle,
    state: SharedCodexActivity,
) -> std::io::Result<()> {
    let mut buf = [0; 8192];
    let mut used = 0;
    let (status, body) = loop {
        let n = stream.read(&mut buf[used..]).await?;
        if n == 0 {
            return Ok(());
        }
        used += n;
        match parse(&buf[..used]) {
            Ok(None) if used < buf.len() => continue,
            Ok(Some(Message::Hook(hook))) => {
                state
                    .lock()
                    .expect("Codex bridge")
                    .receive(hook, Instant::now());
            }
            Ok(Some(Message::Agent(payload))) => {
                if let Err(err) = app.emit("agent-state", payload) {
                    eprintln!("广播桌宠事件失败: {err}");
                    break ("500 Internal Server Error", r#"{"ok":false}"#);
                }
            }
            _ => break ("400 Bad Request", r#"{"ok":false}"#),
        }
        break ("200 OK", r#"{"ok":true}"#);
    };
    let reply = format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    stream.write_all(reply.as_bytes()).await
}

pub fn spawn(app: AppHandle, state: SharedCodexActivity) {
    tauri::async_runtime::spawn(async move {
        let listener = loop {
            match TcpListener::bind("127.0.0.1:17340").await {
                Ok(listener) => {
                    state.lock().expect("Codex bridge").port_error = false;
                    break listener;
                }
                Err(err) => {
                    {
                        let mut bridge = state.lock().expect("Codex bridge");
                        if !bridge.port_error {
                            eprintln!("桌宠联动端口 17340 启动失败: {err}");
                        }
                        bridge.port_error = true;
                    }
                    if err.kind() != std::io::ErrorKind::AddrInUse {
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        };
        // Reserve a slot before accepting so slow clients cannot spawn unlimited tasks.
        let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(16));
        loop {
            let permit = slots
                .clone()
                .acquire_owned()
                .await
                .expect("listener semaphore");
            match listener.accept().await {
                Ok((stream, _)) => {
                    let handler = serve(stream, app.clone(), state.clone());
                    tauri::async_runtime::spawn(async move {
                        let _permit = permit;
                        match tokio::time::timeout(Duration::from_secs(2), handler).await {
                            Ok(Ok(())) => {}
                            Ok(Err(err)) => eprintln!("桌宠联动通信失败: {err}"),
                            Err(_) => eprintln!("桌宠联动请求超时"),
                        }
                    });
                }
                Err(err) => {
                    eprintln!("接受桌宠联动连接失败: {err}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_hook_and_rejected_requests() {
        let body = r#"{"turn":"t-1","event":"shell","call":"call_1"}"#;
        let req = format!(
            "POST /codex/v1 HTTP/1.1\r\nContent-Length: {}\r\nX-Dragon-Pet: 1\r\n\r\n{body}",
            body.len()
        );
        for end in 0..req.len() {
            assert!(parse(&req.as_bytes()[..end]).unwrap().is_none());
        }
        assert!(matches!(parse(req.as_bytes()), Ok(Some(Message::Hook(_)))));
        for invalid in ["Origin: null", "Transfer-Encoding: chunked", "x: 1"] {
            assert!(parse(req.replace("X-Dragon-Pet: 1", invalid).as_bytes()).is_err());
        }
        assert!(parse(req.replace("shell", "other").as_bytes()).is_err());
        assert!(matches!(
            parse(b"POST / HTTP/1.1\r\nContent-Length: 16\r\n\r\n{\"state\":\"idle\"}"),
            Ok(Some(Message::Agent(_)))
        ));
    }
}
