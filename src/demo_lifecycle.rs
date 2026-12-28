use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use unbound_app::control_plane::{
    InstanceManifest, connect_ipc, list_active_manifests, resolve_instances_dir,
};

pub const DEFAULT_HEALTH_PROBE_TIMEOUT: Duration = Duration::from_millis(800);
pub const DEFAULT_GRACEFUL_EXIT_TIMEOUT: Duration = Duration::from_secs(5);
const GRACEFUL_EXIT_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DemoHealthStatus {
    pub pid: u32,
    pub reachable: bool,
    pub status: Option<String>,
    pub detail: Option<Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoStopOutcome {
    AlreadyExited,
    GracefulExit,
    ForcedKillAfterTimeout,
    ForcedKillWithoutControlPlane,
}

#[must_use]
pub fn find_child_manifest(pid: u32, instances_dir: Option<&Path>) -> Option<InstanceManifest> {
    let resolved = match instances_dir {
        Some(dir) => dir.to_path_buf(),
        None => resolve_instances_dir(None),
    };
    list_active_manifests(&resolved, None)
        .into_iter()
        .find(|m| m.pid == pid)
}

pub fn invoke_instance_capability(
    manifest: &InstanceManifest,
    capability: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let body = serde_json::to_vec(&json!({ "params": params }))
        .map_err(|err| format!("failed to serialize capability request: {err}"))?;
    let path = format!("/ext/{capability}");
    let auth_header = manifest
        .token
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\n{auth_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );

    if let Some(ref ipc) = manifest.ipc_endpoint
        && !ipc.trim().is_empty()
        && let Ok(mut stream) = connect_ipc(ipc, timeout)
    {
        return exchange_http_json(&mut stream, request.as_bytes(), &body);
    }

    let addr = manifest.addr.trim();
    if addr.is_empty() {
        return Err("instance manifest exposes no reachable IPC or HTTP endpoint".to_owned());
    }
    let sock_addr: SocketAddr = addr
        .parse()
        .map_err(|err| format!("invalid control-plane HTTP endpoint `{addr}`: {err}"))?;
    let mut stream = TcpStream::connect_timeout(&sock_addr, timeout)
        .map_err(|err| format!("failed to connect to control-plane endpoint `{addr}`: {err}"))?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    exchange_http_json(&mut stream, request.as_bytes(), &body)
}

fn exchange_http_json<S: Read + Write>(
    stream: &mut S,
    header_bytes: &[u8],
    body_bytes: &[u8],
) -> Result<Value, String> {
    stream
        .write_all(header_bytes)
        .and_then(|()| stream.write_all(body_bytes))
        .and_then(|()| stream.flush())
        .map_err(|err| format!("failed to write control-plane HTTP request: {err}"))?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader
        .read_line(&mut status_line)
        .map_err(|err| format!("failed to read control-plane HTTP status line: {err}"))?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status line: `{}`", status_line.trim()))?;

    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let n = reader
            .read_line(&mut line)
            .map_err(|err| format!("failed to read control-plane HTTP header: {err}"))?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
            && let Ok(len) = v.trim().parse::<usize>()
        {
            content_length = Some(len);
        }
    }

    let mut resp_bytes = Vec::new();
    if let Some(len) = content_length {
        resp_bytes.resize(len, 0);
        reader
            .read_exact(&mut resp_bytes)
            .map_err(|err| format!("failed to read control-plane HTTP body: {err}"))?;
    } else {
        reader
            .read_to_end(&mut resp_bytes)
            .map_err(|err| format!("failed to read control-plane HTTP body: {err}"))?;
    }

    let parsed: Value = serde_json::from_slice(&resp_bytes).unwrap_or(Value::Null);
    if (200..300).contains(&status_code) {
        Ok(parsed)
    } else {
        Err(format!(
            "control-plane returned HTTP {status_code}: {}",
            String::from_utf8_lossy(&resp_bytes)
        ))
    }
}

#[must_use]
pub fn probe_manifest_health(manifest: &InstanceManifest, timeout: Duration) -> DemoHealthStatus {
    match invoke_instance_capability(manifest, "app.health", json!({}), timeout) {
        Ok(value) => {
            let status = value
                .get("status")
                .and_then(Value::as_str)
                .map(str::to_owned);
            DemoHealthStatus {
                pid: manifest.pid,
                reachable: true,
                status,
                detail: Some(value),
            }
        }
        Err(_) => DemoHealthStatus {
            pid: manifest.pid,
            reachable: false,
            status: None,
            detail: None,
        },
    }
}

#[must_use]
pub fn probe_demo_pid_health(
    pid: u32,
    instances_dir: Option<&Path>,
    timeout: Duration,
) -> DemoHealthStatus {
    match find_child_manifest(pid, instances_dir) {
        Some(manifest) => probe_manifest_health(&manifest, timeout),
        None => DemoHealthStatus {
            pid,
            reachable: false,
            status: None,
            detail: None,
        },
    }
}

#[must_use]
pub fn probe_demo_health(
    child: &Child,
    instances_dir: Option<&Path>,
    timeout: Duration,
) -> DemoHealthStatus {
    probe_demo_pid_health(child.id(), instances_dir, timeout)
}

pub fn stop_demo_process(
    child: &mut Child,
    reason: &str,
    graceful_timeout: Duration,
    instances_dir: Option<&Path>,
) -> DemoStopOutcome {
    if matches!(child.try_wait(), Ok(Some(_))) {
        return DemoStopOutcome::AlreadyExited;
    }

    let pid = child.id();
    let Some(manifest) = find_child_manifest(pid, instances_dir) else {
        let _ = child.kill();
        let _ = child.wait();
        return DemoStopOutcome::ForcedKillWithoutControlPlane;
    };

    let probe_timeout = graceful_timeout.min(DEFAULT_HEALTH_PROBE_TIMEOUT);
    let _ = invoke_instance_capability(
        &manifest,
        "app.graceful_exit",
        json!({ "reason": reason, "timeout_ms": graceful_timeout.as_millis() as u64 }),
        probe_timeout,
    );

    let deadline = Instant::now() + graceful_timeout;
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(_)) => return DemoStopOutcome::GracefulExit,
            Ok(None) => std::thread::sleep(GRACEFUL_EXIT_POLL_INTERVAL),
            Err(_) => return DemoStopOutcome::GracefulExit,
        }
    }

    let _ = child.kill();
    let _ = child.wait();
    DemoStopOutcome::ForcedKillAfterTimeout
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use unbound_app::control_plane::{InstanceManifest, write_manifest};

    use super::*;

    fn spawn_sleeper() -> Child {
        #[cfg(unix)]
        {
            Command::new("sleep")
                .arg("30")
                .spawn()
                .expect("spawn sleep")
        }
        #[cfg(windows)]
        {
            Command::new("powershell")
                .args(["-NoProfile", "-Command", "Start-Sleep -Seconds 30"])
                .spawn()
                .expect("spawn powershell sleep")
        }
    }

    fn write_test_manifest(dir: &Path, pid: u32, addr: SocketAddr, token: &str) {
        let manifest = InstanceManifest {
            pid,
            app_name: "test-demo".to_owned(),
            executable: "test-demo".to_owned(),
            addr: addr.to_string(),
            ipc_endpoint: None,
            token: Some(token.to_owned()),
            no_auth: false,
            headless: true,
            started_at_ms: 1,
            windows: Vec::new(),
        };
        write_manifest(dir, &manifest).expect("write test manifest");
    }

    fn spawn_mock_control_plane(
        expected_token: String,
        exit_child_on_graceful: Option<Arc<AtomicBool>>,
        on_graceful_pid: Option<u32>,
    ) -> (SocketAddr, Arc<AtomicBool>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop_flag);
        listener.set_nonblocking(true).expect("set nonblocking");

        std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 4096];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let auth_ok =
                            req.contains(&format!("Authorization: Bearer {expected_token}"));
                        let (status, body) = if !auth_ok {
                            ("401 Unauthorized", r#"{"error":"unauthorized"}"#.to_owned())
                        } else if req.starts_with("POST /ext/app.health ") {
                            ("200 OK", r#"{"status":"healthy","ready":true}"#.to_owned())
                        } else if req.starts_with("POST /ext/app.graceful_exit ") {
                            if let Some(ref flag) = exit_child_on_graceful {
                                flag.store(true, Ordering::Relaxed);
                                if let Some(pid) = on_graceful_pid {
                                    #[cfg(unix)]
                                    let _ = Command::new("kill")
                                        .args(["-TERM", &pid.to_string()])
                                        .status();
                                    #[cfg(windows)]
                                    let _ = Command::new("taskkill")
                                        .args(["/PID", &pid.to_string(), "/F"])
                                        .status();
                                }
                            }
                            ("200 OK", r#"{"accepted":true}"#.to_owned())
                        } else {
                            ("404 Not Found", r#"{"error":"not_found"}"#.to_owned())
                        };
                        let resp = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        (addr, stop_flag)
    }

    #[test]
    fn probe_health_and_graceful_exit_succeed_without_force_kill() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = spawn_sleeper();
        let pid = child.id();
        let graceful_called = Arc::new(AtomicBool::new(false));
        let (addr, server_stop) = spawn_mock_control_plane(
            "tok-graceful".to_owned(),
            Some(Arc::clone(&graceful_called)),
            Some(pid),
        );
        write_test_manifest(dir.path(), pid, addr, "tok-graceful");

        let health = probe_demo_health(&child, Some(dir.path()), Duration::from_secs(2));
        assert!(health.reachable);
        assert_eq!(health.status.as_deref(), Some("healthy"));

        let outcome = stop_demo_process(
            &mut child,
            "test_shutdown",
            Duration::from_secs(3),
            Some(dir.path()),
        );
        server_stop.store(true, Ordering::Relaxed);

        assert!(graceful_called.load(Ordering::Relaxed));
        assert_eq!(outcome, DemoStopOutcome::GracefulExit);
    }

    #[test]
    fn unresponsive_demo_falls_back_to_force_kill_after_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = spawn_sleeper();
        let pid = child.id();
        let (addr, server_stop) = spawn_mock_control_plane("tok-timeout".to_owned(), None, None);
        write_test_manifest(dir.path(), pid, addr, "tok-timeout");

        let outcome = stop_demo_process(
            &mut child,
            "test_timeout",
            Duration::from_millis(200),
            Some(dir.path()),
        );
        server_stop.store(true, Ordering::Relaxed);

        assert_eq!(outcome, DemoStopOutcome::ForcedKillAfterTimeout);
        assert!(matches!(child.try_wait(), Ok(Some(_))));
    }

    #[test]
    fn demo_without_control_plane_manifest_falls_back_to_force_kill() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = spawn_sleeper();

        let outcome = stop_demo_process(
            &mut child,
            "test_no_manifest",
            Duration::from_millis(200),
            Some(dir.path()),
        );

        assert_eq!(outcome, DemoStopOutcome::ForcedKillWithoutControlPlane);
        assert!(matches!(child.try_wait(), Ok(Some(_))));
    }
}
