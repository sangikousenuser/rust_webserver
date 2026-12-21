# RustHTTPd

Apache の柔軟さ（ディレクトリ単位の設定）と Nginx の速さ（非同期イベント駆動）を組み合わせることを目指した、Rust 製の Web サーバーです。現在は HTTP/1.1 の静的ファイル配信だけに対応した試作段階です。

> **注意**：本番環境では使わないでください。既知の脆弱性があります（[ROADMAP.md](ROADMAP.md) の Phase 0.5.1 を参照）。

## 機能
- Tokio による非同期 HTTP/1.1 と Keep-Alive
- 静的ファイルのメモリキャッシュ、`ETag` / `304 Not Modified`
- `.htaccess` に相当するディレクトリ単位の設定ファイル `.rws.toml`（ヘッダー、リダイレクト、アクセス拒否、`Cache-Control`）

## 使い方
```bash
cargo build --release
./target/release/rust_webserver          # http://127.0.0.1:8080/ で site/ を配信
```

## ベンチマーク
Nginx / Apache と比較するスクリプトです（macOS で、Homebrew の `nginx` と OS 付属の `httpd` を使います）。
```bash
python3 bench/run_benchmark.py
```

## ロードマップ
[ROADMAP.md](ROADMAP.md)
