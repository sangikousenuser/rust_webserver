use clap::Parser;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[derive(Debug, Parser)]
#[command(name = "bench", about = "High-throughput async HTTP/1.1 load generator")]
struct Args {
    /// Target host:port (e.g. 127.0.0.1:8080)
    #[arg(long)]
    addr: String,

    /// Request path (e.g. /)
    #[arg(long, default_value = "/")]
    path: String,

    /// Concurrent connections
    #[arg(short = 'c', long, default_value_t = 64)]
    connections: usize,

    /// Duration in seconds
    #[arg(short = 'd', long, default_value_t = 8)]
    duration: u64,

    /// Warmup duration in seconds
    #[arg(short = 'w', long, default_value_t = 2)]
    warmup: u64,

    /// Worker threads for load generator
    #[arg(short = 't', long, default_value_t = 6)]
    threads: usize,

    /// Disable HTTP keep-alive (one request per TCP connection)
    #[arg(long)]
    close: bool,
}

#[derive(Default)]
struct WorkerStats {
    requests: u64,
    ok_2xx: u64,
    non_2xx: u64,
    errors: u64,
    bytes_read: u64,
    latencies_us: Vec<u32>,
}

fn main() {
    let args = Args::parse();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(args.threads.max(1))
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");

    rt.block_on(run(args));
}

async fn run(args: Args) {
    let conn_header = if args.close { "close" } else { "keep-alive" };
    let request_bytes = Arc::new(
        format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: rws-bench/0.1\r\nAccept: */*\r\nConnection: {}\r\n\r\n",
            args.path, args.addr, conn_header
        )
        .into_bytes(),
    );

    let addr = Arc::new(args.addr.clone());
    let close_each = args.close;

    // Warmup phase
    if args.warmup > 0 {
        let stop = Arc::new(AtomicBool::new(false));
        let mut handles = Vec::with_capacity(args.connections);
        for _ in 0..args.connections {
            let addr = Arc::clone(&addr);
            let req = Arc::clone(&request_bytes);
            let stop = Arc::clone(&stop);
            handles.push(tokio::spawn(async move {
                run_worker(addr, req, stop, close_each, false).await
            }));
        }
        tokio::time::sleep(Duration::from_secs(args.warmup)).await;
        stop.store(true, Ordering::Relaxed);
        for h in handles {
            let _ = h.await;
        }
    }

    // Measurement phase
    let stop = Arc::new(AtomicBool::new(false));
    let total_reqs_live = Arc::new(AtomicU64::new(0));
    let start = Instant::now();

    let mut handles = Vec::with_capacity(args.connections);
    for _ in 0..args.connections {
        let addr = Arc::clone(&addr);
        let req = Arc::clone(&request_bytes);
        let stop = Arc::clone(&stop);
        let counter = Arc::clone(&total_reqs_live);
        handles.push(tokio::spawn(async move {
            let stats = run_worker(addr, req, stop, close_each, true).await;
            counter.fetch_add(stats.requests, Ordering::Relaxed);
            stats
        }));
    }

    tokio::time::sleep(Duration::from_secs(args.duration)).await;
    stop.store(true, Ordering::Relaxed);

    let mut merged = WorkerStats::default();
    for h in handles {
        if let Ok(s) = h.await {
            merged.requests += s.requests;
            merged.ok_2xx += s.ok_2xx;
            merged.non_2xx += s.non_2xx;
            merged.errors += s.errors;
            merged.bytes_read += s.bytes_read;
            merged.latencies_us.extend_from_slice(&s.latencies_us);
        }
    }

    let elapsed = start.elapsed().as_secs_f64();
    let rps = merged.requests as f64 / elapsed;
    let mb_per_sec = (merged.bytes_read as f64 / (1024.0 * 1024.0)) / elapsed;

    merged.latencies_us.sort_unstable();
    let (avg_ms, p50_ms, p95_ms, p99_ms) = if merged.latencies_us.is_empty() {
        (0.0, 0.0, 0.0, 0.0)
    } else {
        let sum: u64 = merged.latencies_us.iter().map(|&v| v as u64).sum();
        let avg = (sum as f64 / merged.latencies_us.len() as f64) / 1000.0;
        let pct = |p: f64| -> f64 {
            let idx = ((merged.latencies_us.len() - 1) as f64 * p) as usize;
            merged.latencies_us[idx] as f64 / 1000.0
        };
        (avg, pct(0.50), pct(0.95), pct(0.99))
    };

    // Output JSON for automated benchmark harness
    println!(
        "{{\"requests\":{},\"ok_2xx\":{},\"non_2xx\":{},\"errors\":{},\"elapsed_sec\":{:.4},\"rps\":{:.2},\"mb_per_sec\":{:.2},\"avg_ms\":{:.3},\"p50_ms\":{:.3},\"p95_ms\":{:.3},\"p99_ms\":{:.3}}}",
        merged.requests,
        merged.ok_2xx,
        merged.non_2xx,
        merged.errors,
        elapsed,
        rps,
        mb_per_sec,
        avg_ms,
        p50_ms,
        p95_ms,
        p99_ms
    );
}

async fn run_worker(
    addr: Arc<String>,
    req: Arc<Vec<u8>>,
    stop: Arc<AtomicBool>,
    close_each: bool,
    record_latency: bool,
) -> WorkerStats {
    let mut stats = WorkerStats::default();
    if record_latency {
        stats.latencies_us.reserve(16_384);
    }
    let mut buf = vec![0u8; 8192];
    let mut stream: Option<TcpStream> = None;
    let mut sample_counter: u64 = 0;

    while !stop.load(Ordering::Relaxed) {
        if stream.is_none() {
            match TcpStream::connect(addr.as_str()).await {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    stream = Some(s);
                }
                Err(_) => {
                    stats.errors += 1;
                    tokio::time::sleep(Duration::from_millis(1)).await;
                    continue;
                }
            }
        }

        let s = stream.as_mut().unwrap();
        let t0 = Instant::now();
        if s.write_all(&req).await.is_err() {
            stats.errors += 1;
            stream = None;
            continue;
        }

        match read_http_response(s, &mut buf).await {
            Ok((status, total_bytes, server_close)) => {
                stats.requests += 1;
                stats.bytes_read += total_bytes as u64;
                if (200..300).contains(&status) {
                    stats.ok_2xx += 1;
                } else {
                    stats.non_2xx += 1;
                }
                if record_latency {
                    // Sample every 4th request if huge volume to keep client memory tiny
                    sample_counter += 1;
                    if sample_counter % 4 == 0 {
                        let us = t0.elapsed().as_micros().min(u32::MAX as u128) as u32;
                        stats.latencies_us.push(us);
                    }
                }
                if close_each || server_close {
                    stream = None;
                }
            }
            Err(_) => {
                stats.errors += 1;
                stream = None;
            }
        }
    }

    stats
}

async fn read_http_response(
    stream: &mut TcpStream,
    buf: &mut Vec<u8>,
) -> std::io::Result<(u16, usize, bool)> {
    let mut filled = 0usize;
    let header_end;

    loop {
        if filled == buf.len() {
            buf.resize(buf.len() * 2, 0);
        }
        let n = stream.read(&mut buf[filled..]).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "eof before headers",
            ));
        }
        filled += n;
        if let Some(pos) = find_header_end(&buf[..filled]) {
            header_end = pos;
            break;
        }
    }

    let headers_str = std::str::from_utf8(&buf[..header_end]).unwrap_or("");
    let status = headers_str
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(0);

    let mut content_length: Option<usize> = None;
    let mut server_close = false;
    for line in headers_str.lines().skip(1) {
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().ok();
            } else if k.eq_ignore_ascii_case("connection")
                && v.trim().eq_ignore_ascii_case("close")
            {
                server_close = true;
            }
        }
    }

    let body_already = filled - header_end;
    let total_bytes = if let Some(cl) = content_length {
        let mut remaining = cl.saturating_sub(body_already);
        while remaining > 0 {
            let chunk = remaining.min(buf.len());
            let n = stream.read(&mut buf[..chunk]).await?;
            if n == 0 {
                break;
            }
            remaining -= n;
        }
        header_end + cl
    } else {
        // Fallback: read until EOF
        let mut extra = 0;
        loop {
            let n = stream.read(buf).await?;
            if n == 0 {
                break;
            }
            extra += n;
        }
        server_close = true;
        filled + extra
    };

    Ok((status, total_bytes, server_close))
}

#[inline]
fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|pos| pos + 4)
}
