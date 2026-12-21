use crate::config::{DirConfig, ServerConfig};
use crate::http::{mime_type_for_path, PrebuiltResponse};
use crate::middleware::{apply_middlewares, RequestDecision};
use arc_swap::ArcSwap;
use bytes::Bytes;
use dashmap::DashMap;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 1秒ごとに更新されるロックフリー Date ヘッダーキャッシュ
pub struct DateHeaderCache {
    current: ArcSwap<Bytes>,
}

impl DateHeaderCache {
    pub fn new() -> Arc<Self> {
        let initial = Self::format_now();
        Arc::new(Self {
            current: ArcSwap::from_pointee(initial),
        })
    }

    fn format_now() -> Bytes {
        let date = httpdate::fmt_http_date(SystemTime::now());
        Bytes::from(format!("\r\nDate: {}\r\n\r\n", date))
    }

    pub fn spawn_updater(self: &Arc<Self>) {
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(1));
            loop {
                interval.tick().await;
                this.current.store(Arc::new(Self::format_now()));
            }
        });
    }

    #[inline]
    pub fn load(&self) -> Arc<Bytes> {
        self.current.load_full()
    }
}

struct CachedEntry {
    response: Arc<PrebuiltResponse>,
    expires_at: Instant,
    tracked_files: Vec<(PathBuf, Option<SystemTime>)>,
}

/// 静的ファイル & ディレクトリ単位設定 (`.rws.toml`) のインメモリキャッシュ
pub struct SiteEngine {
    config: Arc<ServerConfig>,
    canonical_root: PathBuf,
    cache: DashMap<String, CachedEntry>,
    not_found: Arc<PrebuiltResponse>,
    forbidden: Arc<PrebuiltResponse>,
    method_not_allowed: Arc<PrebuiltResponse>,
    bad_request: Arc<PrebuiltResponse>,
}

impl SiteEngine {
    pub fn new(config: Arc<ServerConfig>) -> Result<Self, String> {
        let canonical_root = std::fs::canonicalize(&config.root).map_err(|e| {
            format!(
                "Failed to resolve document root '{}': {}",
                config.root.display(),
                e
            )
        })?;

        Ok(Self {
            config,
            canonical_root,
            cache: DashMap::new(),
            not_found: Arc::new(PrebuiltResponse::build_simple_error(404, "Not Found")),
            forbidden: Arc::new(PrebuiltResponse::build_simple_error(403, "Forbidden")),
            method_not_allowed: Arc::new(PrebuiltResponse::build_simple_error(
                405,
                "Method Not Allowed",
            )),
            bad_request: Arc::new(PrebuiltResponse::build_simple_error(400, "Bad Request")),
        })
    }

    #[inline]
    pub fn method_not_allowed(&self) -> Arc<PrebuiltResponse> {
        Arc::clone(&self.method_not_allowed)
    }

    #[inline]
    pub fn bad_request(&self) -> Arc<PrebuiltResponse> {
        Arc::clone(&self.bad_request)
    }

    /// URLパスに対するレスポンスを返す（キャッシュヒット時はゼロstat・ゼロコピー）
    #[inline]
    pub fn resolve(&self, req_path: &str) -> Arc<PrebuiltResponse> {
        let now = Instant::now();

        // Fast path: 有効期限内のキャッシュヒット
        if let Some(entry) = self.cache.get(req_path) {
            if now < entry.expires_at {
                return Arc::clone(&entry.response);
            }
        }

        self.resolve_slow(req_path, now)
    }

    fn resolve_slow(&self, req_path: &str, now: Instant) -> Arc<PrebuiltResponse> {
        let ttl = Duration::from_millis(self.config.cache_ttl_ms);

        // 期限切れエントリの mtime を再検証し、未変更なら再読み込みせず TTL を延長
        if let Some(mut entry) = self.cache.get_mut(req_path) {
            if Self::all_mtimes_unchanged(&entry.tracked_files) {
                entry.expires_at = now + ttl;
                return Arc::clone(&entry.response);
            }
        }

        // ミスまたは変更検知: ディスクから解決して再構築
        let (response, tracked_files) = self.build_response_from_disk(req_path);
        let entry = CachedEntry {
            response: Arc::clone(&response),
            expires_at: now + ttl,
            tracked_files,
        };
        if self.cache.len() < 10_000 {
            self.cache.insert(req_path.to_string(), entry);
        }
        response
    }

    fn all_mtimes_unchanged(tracked: &[(PathBuf, Option<SystemTime>)]) -> bool {
        for (path, old_mtime) in tracked {
            let current = std::fs::metadata(path).and_then(|m| m.modified()).ok();
            if &current != old_mtime {
                return false;
            }
        }
        true
    }

    fn build_response_from_disk(
        &self,
        req_path: &str,
    ) -> (Arc<PrebuiltResponse>, Vec<(PathBuf, Option<SystemTime>)>) {
        let mut tracked = Vec::new();

        // 1. グローバルリダイレクト
        if let Some(rule) = self.config.redirects.get(req_path) {
            return (
                Arc::new(PrebuiltResponse::build_redirect(rule.status, &rule.to)),
                tracked,
            );
        }

        // 2. パス正規化 & トラバーサル防止
        let rel_path = match sanitize_url_path(req_path) {
            Some(p) => p,
            None => return (Arc::clone(&self.forbidden), tracked),
        };

        // 設定ファイル (.rws.toml) 自体へのアクセスは常に禁止
        if self.config.allow_dir_config {
            if let Some(name) = rel_path.file_name().and_then(|n| n.to_str()) {
                if name == self.config.dir_config_filename {
                    return (Arc::clone(&self.forbidden), tracked);
                }
            }
        }

        let mut target = self.canonical_root.join(&rel_path);

        // 3. Apache互換のディレクトリ階層設定 (.rws.toml) を root から対象ディレクトリまで収集＆マージ
        let dir_for_config = if target.is_dir() {
            target.clone()
        } else {
            target
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| self.canonical_root.clone())
        };

        let merged_dir_cfg = if self.config.allow_dir_config {
            self.collect_dir_config(&dir_for_config, &mut tracked)
        } else {
            DirConfig::default()
        };

        // 4. ミドルウェア判定（アクセス制御・ディレクトリ単位リダイレクト等）
        match apply_middlewares(req_path, &rel_path, &merged_dir_cfg) {
            RequestDecision::Allow => {}
            RequestDecision::Forbidden => return (Arc::clone(&self.forbidden), tracked),
            RequestDecision::Redirect { status, to } => {
                return (
                    Arc::new(PrebuiltResponse::build_redirect(status, &to)),
                    tracked,
                );
            }
        }

        // 5. ディレクトリの場合はインデックスファイル解決
        if target.is_dir() {
            let index_name = merged_dir_cfg
                .index
                .as_deref()
                .unwrap_or(&self.config.index);
            target.push(index_name);
        }

        // シンボリックリンクによるルート外脱出チェック
        let canonical_target = match std::fs::canonicalize(&target) {
            Ok(p) => p,
            Err(_) => {
                tracked.push((target, None));
                return (Arc::clone(&self.not_found), tracked);
            }
        };

        if !canonical_target.starts_with(&self.canonical_root) {
            return (Arc::clone(&self.forbidden), tracked);
        }

        let meta = match std::fs::metadata(&canonical_target) {
            Ok(m) if m.is_file() => m,
            _ => return (Arc::clone(&self.not_found), tracked),
        };

        let mtime = meta.modified().ok();
        tracked.push((canonical_target.clone(), mtime));

        let file_bytes = match std::fs::read(&canonical_target) {
            Ok(b) => Bytes::from(b),
            Err(_) => return (Arc::clone(&self.forbidden), tracked),
        };

        let content_type = mime_type_for_path(&canonical_target);
        let etag = mtime.map(|t| {
            let secs = t
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            format!("\"{:x}-{:x}\"", meta.len(), secs)
        });

        // グローバルヘッダー + ディレクトリ単位ヘッダーを合成
        let mut extra_headers: BTreeMap<String, String> = self.config.headers.clone();
        if let Some(ref cc) = merged_dir_cfg.cache_control {
            extra_headers.insert("Cache-Control".to_string(), cc.clone());
        }
        for (k, v) in &merged_dir_cfg.headers {
            extra_headers.insert(k.clone(), v.clone());
        }

        let resp = Arc::new(PrebuiltResponse::build_static(
            200,
            content_type,
            etag,
            &extra_headers,
            file_bytes,
        ));

        (resp, tracked)
    }

    fn collect_dir_config(
        &self,
        dir: &Path,
        tracked: &mut Vec<(PathBuf, Option<SystemTime>)>,
    ) -> DirConfig {
        let mut merged = DirConfig::default();

        let rel = match dir.strip_prefix(&self.canonical_root) {
            Ok(r) => r,
            Err(_) => return merged,
        };

        let mut cursor = self.canonical_root.clone();
        // ルートディレクトリ自身の .rws.toml
        self.apply_single_dir_config(&cursor, &mut merged, tracked);

        // サブディレクトリを順に辿ってマージ（Apacheの階層継承と同じ挙動）
        for comp in rel.components() {
            if let Component::Normal(seg) = comp {
                cursor.push(seg);
                self.apply_single_dir_config(&cursor, &mut merged, tracked);
            }
        }

        merged
    }

    fn apply_single_dir_config(
        &self,
        dir: &Path,
        merged: &mut DirConfig,
        tracked: &mut Vec<(PathBuf, Option<SystemTime>)>,
    ) {
        let cfg_path = dir.join(&self.config.dir_config_filename);
        let mtime = std::fs::metadata(&cfg_path)
            .and_then(|m| m.modified())
            .ok();
        tracked.push((cfg_path.clone(), mtime));
        if mtime.is_some() {
            if let Some(cfg) = DirConfig::load(&cfg_path) {
                merged.merge_from(&cfg);
            }
        }
    }
}

fn sanitize_url_path(raw: &str) -> Option<PathBuf> {
    if raw.contains('\0') {
        return None;
    }
    let decoded = percent_decode_basic(raw);
    let trimmed = decoded.trim_start_matches('/');
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(c) => out.push(c),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

fn percent_decode_basic(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (from_hex(bytes[i + 1]), from_hex(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
