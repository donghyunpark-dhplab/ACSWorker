//! The built-in file server for Download: plain HTTP/1.1 `GET` and `HEAD` of the files directly in
//! one folder, nothing else (no sub-folders, no listing). A name holds only letters, digits and
//! `. _ -`, so a URL never needs escaping and never leaves the folder.

use std::io;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{CONTENT_LENGTH, CONTENT_TYPE};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use crate::devices::{Devices, Served};

/// Whether `name` may be served: letters, digits, `.`, `_`, `-`; not hidden, not `.` or `..`.
pub fn servable_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The files the server can serve from `dir`, by name, with their sizes. Files whose names it
/// would not serve are left out.
pub fn files(dir: &Path) -> io::Result<Vec<(String, u64)>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        if let Some(name) = entry.file_name().to_str().filter(|n| servable_name(n)) {
            out.push((name.to_owned(), meta.len()));
        }
    }
    out.sort();
    Ok(out)
}

/// This PC's address on the way to `device`: the address a Download URL must name so that the
/// device can reach the file server. A UDP `connect` only picks the route; nothing is sent.
pub fn local_addr_towards(device: IpAddr) -> io::Result<IpAddr> {
    let any: IpAddr = if device.is_ipv4() { [0, 0, 0, 0].into() } else { [0u16; 8].into() };
    let socket = UdpSocket::bind((any, 0))?;
    socket.connect((device, 9))?;
    Ok(socket.local_addr()?.ip())
}

/// The URL of `name` on the file server at `port`, as `device` reaches it.
pub fn file_url(device: IpAddr, port: u16, name: &str) -> io::Result<String> {
    let host = local_addr_towards(device)?;
    Ok(match host {
        IpAddr::V4(a) => format!("http://{a}:{port}/{name}"),
        IpAddr::V6(a) => format!("http://[{a}]:{port}/{name}"),
    })
}

fn plain(status: StatusCode) -> Response<Full<Bytes>> {
    let mut r = Response::new(Full::new(Bytes::new()));
    *r.status_mut() = status;
    r
}

async fn answer(req: Request<Incoming>, dir: &Path, remote: SocketAddr, devices: &Devices) -> Response<Full<Bytes>> {
    let head = req.method() == Method::HEAD;
    if req.method() != Method::GET && !head {
        return plain(StatusCode::METHOD_NOT_ALLOWED);
    }
    let name = req.uri().path().trim_start_matches('/');
    if !servable_name(name) {
        return plain(StatusCode::NOT_FOUND);
    }
    let path = dir.join(name);
    let Ok(data) = tokio::fs::read(&path).await else {
        return plain(StatusCode::NOT_FOUND);
    };
    let len = data.len() as u64;
    let body = if head { Bytes::new() } else { Bytes::from(data) };
    if !head {
        devices.record_served(Served {
            name: name.to_owned(),
            from: remote.ip(),
            bytes: len,
            complete: true,
            at: SystemTime::now(),
        });
    }
    let mut r = Response::new(Full::new(body));
    r.headers_mut().insert(CONTENT_TYPE, "application/octet-stream".parse().expect("a valid header"));
    r.headers_mut().insert(CONTENT_LENGTH, len.into());
    r
}

/// Serves `dir` on `listener` until the runtime stops.
pub(crate) async fn serve(listener: TcpListener, dir: PathBuf, devices: Devices) {
    loop {
        let Ok((stream, remote)) = listener.accept().await else { continue };
        let dir = dir.clone();
        let devices = devices.clone();
        tokio::spawn(async move {
            let service = hyper::service::service_fn(move |req| {
                let dir = dir.clone();
                let devices = devices.clone();
                async move { Ok::<_, std::convert::Infallible>(answer(req, &dir, remote, &devices).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), service).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_are_served() {
        for ok in ["fw.bin", "config_v2.xml", "A-1.tar.gz"] {
            assert!(servable_name(ok), "{ok}");
        }
        for bad in ["", ".", "..", ".hidden", "../x", "a/b", "a\\b", "a b", "%2e%2e", "\u{d55c}"] {
            assert!(!servable_name(bad), "{bad}");
        }
    }

    #[test]
    fn the_url_names_the_address_on_the_way_to_the_device() {
        let url = file_url("127.0.0.1".parse().unwrap(), 7548, "fw.bin").unwrap();
        assert_eq!(url, "http://127.0.0.1:7548/fw.bin");
    }
}
