use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// メインサーバー設定 (Nginx風の構造化されたグローバル設定)
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub listen: String,
    pub root: PathBuf,
    pub index: String,
    pub workers: usize,
    pub access_log: bool,
    pub keepalive_timeout_secs: u64,
    pub max_keepalive_requests: usize,
    pub cache_ttl_ms: u64,
    pub max_cache_file_bytes: usize,
    pub allow_dir_config: bool,
    pub dir_config_filename: String,
    pub headers: BTreeMap<String, String>,
    pub redirects: BTreeMap<String, RedirectRule>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RedirectRule {
    pub to: String,
    #[serde(default = "default_redirect_status")]
    pub status: u16,
}

fn default_redirect_status() -> u16 {
    302
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: "127.0.0.1:8080".to_string(),
            root: PathBuf::from("site"),
            index: "index.html".to_string(),
            workers: 4,
            access_log: true,
            keepalive_timeout_secs: 65,
            max_keepalive_requests: 10000,
            cache_ttl_ms: 2000,
            max_cache_file_bytes: 2 * 1024 * 1024, // 2 MiB
            allow_dir_config: true,
            dir_config_filename: ".rws.toml".to_string(),
            headers: BTreeMap::new(),
            redirects: BTreeMap::new(),
        }
    }
}

impl ServerConfig {
    pub fn load(path: &Path) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path)
            .map_err(|e| format!("Failed to read config {}: {}", path.display(), e))?;
        toml::from_str(&raw)
            .map_err(|e| format!("Failed to parse config {}: {}", path.display(), e))
    }
}

/// Apache の `.htaccess` に相当するディレクトリ単位の動的設定 (`.rws.toml`)
/// サーバー再起動なしで自動リロードされ、メモリにキャッシュされるため高速。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct DirConfig {
    pub index: Option<String>,
    pub headers: BTreeMap<String, String>,
    pub deny_files: Vec<String>,
    pub redirects: BTreeMap<String, RedirectRule>,
    pub cache_control: Option<String>,
}

impl DirConfig {
    pub fn load(path: &Path) -> Option<Self> {
        let raw = std::fs::read_to_string(path).ok()?;
        toml::from_str(&raw).ok()
    }

    pub fn merge_from(&mut self, child: &DirConfig) {
        if let Some(ref idx) = child.index {
            self.index = Some(idx.clone());
        }
        for (k, v) in &child.headers {
            self.headers.insert(k.clone(), v.clone());
        }
        for pat in &child.deny_files {
            if !self.deny_files.contains(pat) {
                self.deny_files.push(pat.clone());
            }
        }
        for (k, v) in &child.redirects {
            self.redirects.insert(k.clone(), v.clone());
        }
        if let Some(ref cc) = child.cache_control {
            self.cache_control = Some(cc.clone());
        }
    }
}
