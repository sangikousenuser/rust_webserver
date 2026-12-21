use crate::cache::{DateHeaderCache, SiteEngine};
use crate::config::ServerConfig;
use crate::http::{
    build_not_modified_prefix, parse_http_request, Method, ParseOutcome, PrebuiltResponse,
};
use bytes::{Buf, BytesMut};
use socket2::{Domain, Protocol, Socket, Type};
use std::io::IoSlice;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub async fn run_server(config: Arc<ServerConfig>) -> Result<(), String> {
    let engine = Arc::new(SiteEngine::new(Arc::clone(&config))?);
    let date_cache = DateHeaderCache::new();
    date_cache.spawn_updater();

    let addr: SocketAddr = config
        .listen
        .parse()
        .map_err(|e| format!("Invalid listen address '{}': {}", config.listen, e))?;

    let listener = create_listener(addr)?;
    let access_log = config.access_log;
    let keepalive_timeout = Duration::from_secs(config.keepalive_timeout_secs);
    let max_keepalive_requests = config.max_keepalive_requests;

    eprintln!(
        "RustHTTPd listening on http://{} (root: {}, workers: {}, dir_config: {})",
        addr,
        config.root.display(),
        config.workers,
        if config.allow_dir_config {
            &config.dir_config_filename
        } else {
            "disabled"
        }
    );

    loop {
        tokio::select! {
            accept_res = listener.accept() => {
                let (stream, peer) = match accept_res {
                    Ok(pair) => pair,
                    Err(e) => {
                        eprintln!("accept error: {}", e);
                        continue;
                    }
                };
                let _ = stream.set_nodelay(true);
                let engine = Arc::clone(&engine);
                let date_cache = Arc::clone(&date_cache);
                tokio::spawn(async move {
                    handle_connection(
                        stream,
                        peer,
                        engine,
                        date_cache,
                        access_log,
                        keepalive_timeout,
                        max_keepalive_requests,
                    )
                    .await;
                });
            }
            _ = tokio::signal::ctrl_c() => {
                eprintln!("Shutting down RustHTTPd...");
                break;
            }
        }
    }

    Ok(())
}

fn create_listener(addr: SocketAddr) -> Result<TcpListener, String> {
    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))
        .map_err(|e| format!("socket create error: {}", e))?;
    socket
        .set_reuse_address(true)
        .map_err(|e| format!("SO_REUSEADDR error: {}", e))?;
    socket
        .set_nonblocking(true)
        .map_err(|e| format!("set_nonblocking error: {}", e))?;
    socket
        .bind(&addr.into())
        .map_err(|e| format!("bind {} error: {}", addr, e))?;
    socket
        .listen(4096)
        .map_err(|e| format!("listen error: {}", e))?;

    let std_listener: std::net::TcpListener = socket.into();
    TcpListener::from_std(std_listener).map_err(|e| format!("tokio TcpListener error: {}", e))
}

async fn handle_connection(
    mut stream: TcpStream,
    peer: SocketAddr,
    engine: Arc<SiteEngine>,
    date_cache: Arc<DateHeaderCache>,
    access_log: bool,
    keepalive_timeout: Duration,
    max_keepalive_requests: usize,
) {
    let mut read_buf = BytesMut::with_capacity(4096);
    let mut handled_requests = 0usize;

    loop {
        if read_buf.is_empty() {
            let n = match tokio::time::timeout(keepalive_timeout, stream.read_buf(&mut read_buf))
                .await
            {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => n,
                Ok(Err(_)) | Err(_) => break,
            };
            if n == 0 {
                break;
            }
        }

        loop {
            if read_buf.is_empty() {
                break;
            }

            let outcome = parse_http_request(&read_buf);
            match outcome {
                ParseOutcome::Incomplete => {
                    if read_buf.len() > 16 * 1024 {
                        let resp = engine.bad_request();
                        let date = date_cache.load();
                        let _ = write_response(&mut stream, &resp, &date, false, false).await;
                        return;
                    }
                    let n = match tokio::time::timeout(
                        keepalive_timeout,
                        stream.read_buf(&mut read_buf),
                    )
                    .await
                    {
                        Ok(Ok(0)) => return,
                        Ok(Ok(n)) => n,
                        Ok(Err(_)) | Err(_) => return,
                    };
                    if n == 0 {
                        return;
                    }
                    continue;
                }
                ParseOutcome::BadRequest => {
                    let resp = engine.bad_request();
                    let date = date_cache.load();
                    let _ = write_response(&mut stream, &resp, &date, false, false).await;
                    return;
                }
                ParseOutcome::Complete(req) => {
                    handled_requests += 1;
                    let keep_alive = req.keep_alive && handled_requests < max_keepalive_requests;
                    let method = req.method;
                    let consumed = req.bytes_consumed;

                    let (resp, not_modified) = match method {
                        Method::Get | Method::Head => {
                            let r = engine.resolve(req.path);
                            let is_304 = match (r.etag.as_deref(), req.if_none_match) {
                                (Some(etag), Some(inm)) if inm == etag => true,
                                _ => false,
                            };
                            (r, is_304)
                        }
                        Method::Other => (engine.method_not_allowed(), false),
                    };

                    if access_log {
                        let status = if not_modified { 304 } else { resp.status };
                        eprintln!("{} {:?} {} -> {}", peer.ip(), method, req.path, status);
                    }

                    read_buf.advance(consumed);

                    let date = date_cache.load();
                    let write_res = if not_modified {
                        let prefix = build_not_modified_prefix(
                            resp.etag.as_deref().unwrap_or(""),
                            keep_alive,
                        );
                        write_two_slices(&mut stream, &prefix, &date).await
                    } else {
                        let include_body = method != Method::Head;
                        write_response(&mut stream, &resp, &date, keep_alive, include_body).await
                    };

                    if write_res.is_err() || !keep_alive {
                        return;
                    }
                }
            }
        }
    }
}

async fn write_response(
    stream: &mut TcpStream,
    resp: &PrebuiltResponse,
    date_header: &[u8],
    keep_alive: bool,
    include_body: bool,
) -> std::io::Result<()> {
    let head = if keep_alive {
        &resp.head_keepalive
    } else {
        &resp.head_close
    };

    if include_body && !resp.body.is_empty() {
        write_three_slices(stream, head, date_header, &resp.body).await
    } else {
        write_two_slices(stream, head, date_header).await
    }
}

async fn write_two_slices(
    stream: &mut TcpStream,
    a: &[u8],
    b: &[u8],
) -> std::io::Result<()> {
    let mut slices = [IoSlice::new(a), IoSlice::new(b)];
    write_all_vectored(stream, &mut slices).await
}

async fn write_three_slices(
    stream: &mut TcpStream,
    a: &[u8],
    b: &[u8],
    c: &[u8],
) -> std::io::Result<()> {
    let mut slices = [IoSlice::new(a), IoSlice::new(b), IoSlice::new(c)];
    write_all_vectored(stream, &mut slices).await
}

async fn write_all_vectored(
    stream: &mut TcpStream,
    slices: &mut [IoSlice<'_>],
) -> std::io::Result<()> {
    let mut idx = 0;
    let mut offset = 0;

    while idx < slices.len() {
        let mut to_write: [IoSlice<'_>; 3] = [IoSlice::new(&[]); 3];
        let mut count = 0;

        for (i, s) in slices[idx..].iter().enumerate() {
            let bytes = if i == 0 { &s[offset..] } else { &s[..] };
            if !bytes.is_empty() {
                to_write[count] = IoSlice::new(bytes);
                count += 1;
            }
        }

        if count == 0 {
            break;
        }

        let n = stream.write_vectored(&to_write[..count]).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "failed to write whole buffer",
            ));
        }

        let mut remaining = n;
        while idx < slices.len() && remaining > 0 {
            let avail = slices[idx].len() - offset;
            if remaining < avail {
                offset += remaining;
                remaining = 0;
            } else {
                remaining -= avail;
                idx += 1;
                offset = 0;
            }
        }
    }

    Ok(())
}
