use bytes::{BufMut, Bytes, BytesMut};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Other,
}

#[derive(Debug)]
pub struct ParsedRequest<'a> {
    pub method: Method,
    pub path: &'a str,
    pub keep_alive: bool,
    pub if_none_match: Option<&'a str>,
    pub bytes_consumed: usize,
}

pub enum ParseOutcome<'a> {
    Complete(ParsedRequest<'a>),
    Incomplete,
    BadRequest,
}

pub fn parse_http_request<'a>(buf: &'a [u8]) -> ParseOutcome<'a> {
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut req = httparse::Request::new(&mut headers);

    match req.parse(buf) {
        Ok(httparse::Status::Complete(n)) => {
            let method = match req.method {
                Some("GET") => Method::Get,
                Some("HEAD") => Method::Head,
                Some(_) => Method::Other,
                None => return ParseOutcome::BadRequest,
            };

            let raw_path = match req.path {
                Some(p) => p,
                None => return ParseOutcome::BadRequest,
            };

            // Strip query string
            let path = raw_path.split('?').next().unwrap_or(raw_path);

            let is_http11 = req.version.unwrap_or(1) == 1;
            let mut keep_alive = is_http11;
            let mut if_none_match = None;

            for h in req.headers.iter() {
                if h.name.eq_ignore_ascii_case("connection") {
                    if let Ok(val) = std::str::from_utf8(h.value) {
                        if val.eq_ignore_ascii_case("close") {
                            keep_alive = false;
                        } else if val.eq_ignore_ascii_case("keep-alive") {
                            keep_alive = true;
                        }
                    }
                } else if h.name.eq_ignore_ascii_case("if-none-match") {
                    if let Ok(val) = std::str::from_utf8(h.value) {
                        if_none_match = Some(val.trim());
                    }
                }
            }

            ParseOutcome::Complete(ParsedRequest {
                method,
                path,
                keep_alive,
                if_none_match,
                bytes_consumed: n,
            })
        }
        Ok(httparse::Status::Partial) => ParseOutcome::Incomplete,
        Err(_) => ParseOutcome::BadRequest,
    }
}

pub fn status_reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

pub fn mime_type_for_path(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") | Some("htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("ico") => "image/x-icon",
        Some("txt") => "text/plain; charset=utf-8",
        Some("xml") => "application/xml; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// 事前シリアライズされたレスポンス構成パーツ
/// ホットパスでは `head_prefix` + `date_header` + `head_suffix` (+ `body`) を
/// write_vectored で 1回のシステムコールで送信する。
#[derive(Debug, Clone)]
pub struct PrebuiltResponse {
    pub status: u16,
    pub etag: Option<String>,
    /// "HTTP/1.1 200 OK\r\nServer: RustHTTPd/0.1\r\nContent-Type: ...\r\n..."
    pub head_keepalive: Bytes,
    pub head_close: Bytes,
    pub body: Bytes,
}

impl PrebuiltResponse {
    pub fn build_static(
        status: u16,
        content_type: &str,
        etag: Option<String>,
        extra_headers: &BTreeMap<String, String>,
        body: Bytes,
    ) -> Self {
        let head_keepalive = build_header_prefix(
            status,
            content_type,
            body.len(),
            etag.as_deref(),
            extra_headers,
            true,
        );
        let head_close = build_header_prefix(
            status,
            content_type,
            body.len(),
            etag.as_deref(),
            extra_headers,
            false,
        );
        Self {
            status,
            etag,
            head_keepalive,
            head_close,
            body,
        }
    }

    pub fn build_redirect(status: u16, location: &str) -> Self {
        let mut extra = BTreeMap::new();
        extra.insert("Location".to_string(), location.to_string());
        Self::build_static(
            status,
            "text/plain; charset=utf-8",
            None,
            &extra,
            Bytes::new(),
        )
    }

    pub fn build_simple_error(status: u16, message: &str) -> Self {
        let body = Bytes::from(format!("{} {}\n", status, message));
        Self::build_static(
            status,
            "text/plain; charset=utf-8",
            None,
            &BTreeMap::new(),
            body,
        )
    }
}

fn build_header_prefix(
    status: u16,
    content_type: &str,
    content_length: usize,
    etag: Option<&str>,
    extra_headers: &BTreeMap<String, String>,
    keep_alive: bool,
) -> Bytes {
    let mut buf = BytesMut::with_capacity(256);
    buf.put_slice(b"HTTP/1.1 ");
    buf.put_slice(status.to_string().as_bytes());
    buf.put_slice(b" ");
    buf.put_slice(status_reason(status).as_bytes());
    buf.put_slice(b"\r\nServer: RustHTTPd/0.1\r\nContent-Type: ");
    buf.put_slice(content_type.as_bytes());
    buf.put_slice(b"\r\nContent-Length: ");
    buf.put_slice(content_length.to_string().as_bytes());
    if let Some(tag) = etag {
        buf.put_slice(b"\r\nETag: ");
        buf.put_slice(tag.as_bytes());
    }
    if keep_alive {
        buf.put_slice(b"\r\nConnection: keep-alive");
    } else {
        buf.put_slice(b"\r\nConnection: close");
    }
    for (k, v) in extra_headers {
        buf.put_slice(b"\r\n");
        buf.put_slice(k.as_bytes());
        buf.put_slice(b": ");
        buf.put_slice(v.as_bytes());
    }
    // Date ヘッダーがこの直後に "\r\nDate: ...\r\n\r\n" として連結される
    buf.freeze()
}

pub fn build_not_modified_prefix(etag: &str, keep_alive: bool) -> Bytes {
    let mut buf = BytesMut::with_capacity(128);
    buf.put_slice(b"HTTP/1.1 304 Not Modified\r\nServer: RustHTTPd/0.1\r\nETag: ");
    buf.put_slice(etag.as_bytes());
    if keep_alive {
        buf.put_slice(b"\r\nConnection: keep-alive");
    } else {
        buf.put_slice(b"\r\nConnection: close");
    }
    buf.freeze()
}
