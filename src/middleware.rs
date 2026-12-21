use crate::config::DirConfig;
use std::path::Path;

pub enum RequestDecision {
    Allow,
    Forbidden,
    Redirect { status: u16, to: String },
}

/// Apache モジュールフックに着想を得たミドルウェア評価パイプライン
/// （キャッシュ構築時に評価されるため、実行時オーバーヘッドがほぼゼロ）
pub fn apply_middlewares(
    req_path: &str,
    rel_path: &Path,
    dir_cfg: &DirConfig,
) -> RequestDecision {
    // 1. ディレクトリ単位のアクセス制御 (deny_files)
    if let Some(filename) = rel_path.file_name().and_then(|s| s.to_str()) {
        for pattern in &dir_cfg.deny_files {
            if glob_match(pattern, filename) {
                return RequestDecision::Forbidden;
            }
        }
    }

    // 2. ディレクトリ単位のリダイレクト
    if let Some(rule) = dir_cfg.redirects.get(req_path) {
        return RequestDecision::Redirect {
            status: rule.status,
            to: rule.to.clone(),
        };
    }

    RequestDecision::Allow
}

/// シンプルかつ高速なワイルドカードマッチ (`*` のみサポート: `*.bak`, `secret*` 等)
fn glob_match(pattern: &str, text: &str) -> bool {
    if pattern == "*" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix('*') {
        return text.ends_with(suffix);
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return text.starts_with(prefix);
    }
    pattern == text
}
