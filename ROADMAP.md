# RustHTTPd 完全代替マスターチェックリスト（Nginx × Apache 統合ロードマップ）

本チェックリストは、**RustHTTPd** を「Hello World の MVP」から **Nginx と Apache の実用上の完全代替** に引き上げるための実装単位タスク一覧です。

---

## 前提：これで Apache / Nginx の「完全代用」になるか？

**結論（2026-12-21 レビューで修正）：機能面の主要部分はこのチェックリストでカバーできますが、「99% 完全代替」とは言い切れません。**

チェックボックスを全部埋めても、次の差はすぐには埋まりません：
- **枯れ具合**：Nginx / Apache が 20 年以上かけて潰してきたエッジケースと CVE 対応の積み重ね
- **エコシステム**：サードパーティモジュール、cPanel / Plesk などのホスティングパネル連携、ディストリ公式パッケージ、膨大な解説記事
- **互換性の実証**：「同じ設定で同じ挙動をする」ことは、実装しただけでなく既存のテストスイートで差分検証して初めて言える（Phase 10.4 で追加）

現実的なゴールは「**用途ごとに置き換え可能と実証された範囲を広げていく**」ことです。そのため、下記「マイルストーン」で用途別の完了条件を定義しました。

ただし、設計思想上 **意図的に別方式で代替する領域** が 2 点あります：
1. **Apache インプロセス言語モジュール（`mod_php` / `mod_perl` / `mod_wsgi` 等）**
   - バイナリ直結はメモリ安全性・スケーラビリティを損なうため、現代標準（Nginx 方式）の **FastCGI（PHP-FPM）/ uWSGI / HTTP リバースプロキシ** で代替します（Phase 5）。
2. **既存の C 言語 `.so` 動的モジュール（独自 `mod_*.so` や Nginx C モジュール）のバイナリ互換**
   - 直接ロードはせず、**Wasm プラグイン + 組み込み Lua/Rhai + OWASP CRS 互換 WAF** で機能面を安全に代替します（Phase 7）。

### スコープを明示的に決めるべき領域（**[追加]**）
次の項目は「やる / やらない」をまだ決めていません。決めずに進めると「完全代替」の定義がぶれます。
- [ ] **Nginx `mail` モジュール**（SMTP / IMAP / POP3 プロキシ）：対応するか、スコープ外と明記するか
- [ ] **Windows 対応**：Apache は Windows で本番利用されている。対応するか、Linux / macOS / FreeBSD に限定するか
- [ ] **共有ホスティング用途**（`suexec`、mpm-itk 相当の vhost ごとのユーザー分離、パネル連携）：`.htaccess` の主な利用者はここ
- [ ] **フォワードプロキシ**（Apache `mod_proxy` の `ProxyRequests On`、`CONNECT` トンネル）

---

## 進め方：マイルストーンと完了条件（**[追加]**）

200 項目超を上から順に進めるのは現実的ではありません。用途ごとにリリース単位を切り、各項目に優先度を付けます。

| マイルストーン | 置き換え対象 | 完了条件（これを満たしたら「置き換え可能」と言う） |
|---|---|---|
| **v0.1 静的サイト本番** | 静的サイト配信の Nginx | Phase 0.5 + 1 + 2.1 + 9.3（グレースフル停止・リロード）完了、Linux 上で 24h ソーク合格、nginx-tests の静的配信系サブセット合格 |
| **v0.2 HTTPS** | Let's Encrypt + Nginx 構成 | Phase 2.2〜2.4 完了、`testssl.sh` で A 判定相当、h2spec 全項目合格 |
| **v0.3 リバースプロキシ** | アプリ前段の Nginx | Phase 3 + 4.1〜4.3 完了、Autobahn（WebSocket）合格、バックエンド障害時のカオステスト合格 |
| **v0.4 PHP / Apache 移行** | `.htaccess` を使う Apache | Phase 5.2（FastCGI）+ 6.1〜6.2 + 8.3（`.htaccess` 変換）完了、WordPress / Laravel の実サイトで動作確認 |
| **v1.0** | 汎用 | 上記すべて + Phase 9〜11 完了、設定フォーマットの互換性保証開始 |

- [ ] 全項目に優先度ラベル（`P0` 必須 / `P1` 重要 / `P2` あれば良い）を付ける
- [ ] 各マイルストーンの完了条件を CI で自動判定できるようにする

### 参考にすべき先行 Rust 実装（**[追加]**）
同じ目標を持つプロジェクトが既にあります。設計判断の前に読んでおくと、作り直しを避けられます。
- [ ] **Pingora**（Cloudflare）：リバースプロキシ用フレームワーク。接続プール・ゼロダウンタイム更新の設計が参考になる。Phase 4 を自作するか、Pingora の上に作るかを判断する
- [ ] **River**（ISRG / Prossimo、Pingora ベース）：Nginx 置き換えを目指すリバースプロキシ
- [ ] **Sozu**（Clever Cloud）：設定のホットリロードとワーカー分離の設計
- [ ] **Ferron**：Rust 製の汎用 Web サーバー。ほぼ同じ目標なので、差別化ポイント（`.rws.toml`、移行ツール）を確認する
- [ ] **Caddy**（Go）：自動 HTTPS・管理 API・設定アダプタの設計

---

## Phase 0: MVP（完了済み）
- [x] Tokio マルチスレッド非同期 TCP リスナー & Keep-Alive ループ（[src/server.rs](src/server.rs)）
- [x] `httparse` による HTTP/1.1 リクエスト解析 & 事前シリアライズレスポンス（[src/http.rs](src/http.rs)）
- [x] 基本静的ファイル配信・MIME 判定・`ETag` / `304 Not Modified`・`HEAD` 対応
- [x] ロックフリー 1 秒更新 `Date` ヘッダー & 静的レスポンスインメモリキャッシュ（[src/cache.rs](src/cache.rs)）
- [x] パストラバーサル防止・シンボリックリンク脱出防止・`.rws.toml` 直アクセス拒否（403）
- [x] Apache `.htaccess` 相当の `.rws.toml`（TTL + `mtime` 検証キャッシュ付き）
- [x] Rust / Nginx / Apache 2.4 自動ベンチマーク環境（[bench/run_benchmark.py](bench/run_benchmark.py)）

---

## Phase 0.5: 既知の不具合修正 & アーキテクチャ基盤（**[追加]** 他の全フェーズの前提）

### 0.5.1 レビューで見つかった Phase 0 の不具合（最優先）
- [ ] **[脆弱性] 大文字小文字の違いで `.rws.toml` を読み出せる**：`/.RWS.TOML` や `/.Rws.toml` が `200` で中身を返す（2026-12-21 に実機確認）。macOS（APFS）や Windows のファイルシステムは大文字小文字を区別しないのに、[src/cache.rs:170](src/cache.rs:170) の比較は区別しているため
- [ ] **[脆弱性] `deny_files` も同じ方法で回避できる**：[src/middleware.rs:20](src/middleware.rs:20) の `glob_match` が大文字小文字を区別するため、`.env` を拒否しても `.ENV` は通る
- [ ] 対策：ファイルシステムの大文字小文字の扱いを起動時に検出して比較方法を切り替える。加えて、`.git` / `.env` / `.svn` / `.DS_Store` などのドットファイルを既定で拒否する（Nginx の定番設定 `location ~ /\. { deny all; }` 相当）
- [ ] Phase 0 の「シンボリックリンク脱出防止」は `canonicalize` 後の前方一致チェックのみ。チェックからファイルを開くまでの間に差し替えられる TOCTOU 競合に対応する（`openat` + `O_NOFOLLOW` 方式の検討）
- [ ] ファイル読み込みが `std::fs`（同期 I/O）で Tokio のワーカースレッドを止めている。`spawn_blocking` に移すか、キャッシュミス時の I/O を専用スレッドプールに分ける

### 0.5.2 ベンチマークの妥当性
- [ ] 現在の結果は **macOS・同一マシン上のループバック・自作ベンチツール** での計測。本番の大半は Linux のため、Linux 上で、負荷生成側を別マシンにして再計測する
- [ ] 自作ツール [src/bin/bench.rs](src/bin/bench.rs) の数値を `wrk2` / `oha` / `h2load` と突き合わせて検証する（Coordinated Omission の補正を含めてレイテンシを測る）
- [ ] Apache 256 接続時のエラー（327 件 / 1,811 件）が Apache 本来の限界なのか `MaxRequestWorkers` などの設定不足なのかを切り分け、公平な設定で再計測する
- [ ] 974 B の 1 ファイルだけを全量メモリキャッシュする比較は RustHTTPd に有利。ファイル数が多くキャッシュに乗り切らないケースも測る

### 0.5.3 アーキテクチャ上の先行決定（後から変えると全面改修になるもの）
- [ ] **プロトコル非依存の内部 `Request` / `Response` / Body ストリーム抽象**を最初に作る（元は Phase 2.4 にあった項目。H1 だけを前提に Phase 1〜4 を作ると H2 / H3 対応時に書き直しになる）
- [ ] **プロセスモデルの決定**：単一プロセス（現状）か、マスター + ワーカー（Nginx 方式）か。1 つの panic でサーバー全体が落ちないよう、接続単位の panic 隔離（`catch_unwind`）と、ワーカー異常終了時の自動再起動を設計する
- [ ] **I/O バックエンド**：Tokio（epoll / kqueue）のままにするか、Linux の `io_uring`（`tokio-uring` / `monoio` / `glommio`）を選択肢に入れるか。thread-per-core 型にするかどうかもここで決める
- [ ] **メモリアロケータ**（`mimalloc` / `jemalloc`）の選定と、接続ごとのメモリ上限
- [ ] **設定モデル**：全設定を不変スナップショット（`ArcSwap`）として扱い、リクエストは開始時のスナップショットを最後まで使う。これが Phase 9.3 の無停止リロードの前提になる
- [ ] **ライブラリ化**：本体をライブラリ crate とバイナリ crate に分け、Phase 7 のプラグインや Phase 10 のテストから内部 API を使えるようにする

---

## Phase 1: HTTP/1.1 完全準拠 & 静的配信の本番化

### 1.1 HTTP/1.1 パーサー & メッセージフレーミング完全準拠（RFC 9110 / 9112）
- [ ] 全標準 HTTP メソッド対応（`GET`, `HEAD`, `POST`, `PUT`, `DELETE`, `PATCH`, `OPTIONS`, `CONNECT`, `TRACE` + 拡張メソッド許可設定）
- [ ] `HTTP/1.0` リクエストの正確な扱い（デフォルト `Connection: close`、明示 `Keep-Alive` のみ維持）
- [ ] `Host` ヘッダー必須チェック（HTTP/1.1 で欠落時は `400 Bad Request`）
- [ ] `Content-Length` 付きリクエストボディの非同期ストリーミング読み込み
- [ ] `Transfer-Encoding: chunked` リクエストボディのデコード & トレーラーヘッダー処理
- [ ] `Transfer-Encoding: chunked` レスポンスのストリーミング送信実装
- [ ] `Expect: 100-continue` 受信時の `100 Continue` 応答（またはサイズ超過時の即時 `417`/`413` 拒否）
- [ ] 同一ヘッダー名の複数出現の正確な保持（`Set-Cookie`, `Cookie`, `Via`, `X-Forwarded-For` 等）
- [ ] リクエストターゲットの絶対 URI 形式（`GET http://example.com/path HTTP/1.1`）対応
- [ ] クエリ文字列とパスの正確な分離・UTF-8 パーセントデコード検証（不正バイト列は `400`）
- [ ] HTTP パイプライニング時の順序保証とレスポンスバッファ制御
- [ ] **[追加]** `TRACE` は既定で無効にする（XST 攻撃対策。上の「全メソッド対応」は「パースできる」の意味に留める）。未実装メソッドは `501`、ルートで許可していないメソッドは `405` と `Allow` ヘッダーを返す
- [ ] **[追加]** パス正規化ポリシー：連続スラッシュの統合（Nginx `merge_slashes`）、`%2F` を区切りとして扱うかどうか（Apache `AllowEncodedSlashes`）、ドットセグメントの除去（RFC 3986 §5.2.4）
- [ ] **[追加]** Unicode 正規化（macOS は NFD、Linux は NFC になりやすい）の違いで、同じファイル名が一致しない・アクセス制御をすり抜ける問題への対策
- [ ] **[追加]** Lingering close（Nginx `lingering_close`）：エラー応答の直後に接続を閉じると、クライアントがレスポンスを受け取る前に RST で消えることがある。未読のボディを一定時間読み捨ててから閉じる
- [ ] **[追加]** `keepalive_requests`（1 接続あたりの最大リクエスト数）と `keepalive_timeout` の設定
- [ ] **[追加]** `103 Early Hints` 応答（`Link: rel=preload`）。HTTP/2 Server Push は主要ブラウザで廃止済みのため実装しない

### 1.2 大容量ファイル & ゼロコピー配信
- [ ] `max_cache_file_bytes` 超過ファイルの非同期チャンクストリーミング配信（メモリ使用量を一定に抑制）
- [ ] OS ネイティブ `sendfile`（Linux/macOS）または `tokio::fs::File` バッファプールによるゼロコピー送信
- [ ] 送信バッファサイズ・チャンクサイズ設定（`sendfile_max_chunk` 相当）
- [ ] オープンファイルディスクリプタ（FD）キャッシュと上限管理（Nginx `open_file_cache` 相当）
- [ ] **[追加]** TCP ソケットオプション：`TCP_NODELAY`、`TCP_NOPUSH`（macOS / FreeBSD）/ `TCP_CORK`（Linux）によるヘッダーとボディの 1 パケット化（Nginx `tcp_nopush`）、`TCP_DEFER_ACCEPT` / `TCP_FASTOPEN`
- [ ] **[追加]** ブロッキングするファイル I/O を専用スレッドプールに逃がす（Nginx `aio threads`）。巨大ファイルは `O_DIRECT`（Nginx `directio`）も選べるようにする
- [ ] **[追加]** 動画の疑似ストリーミング（Nginx `mp4` モジュール：`?start=` によるシーク）

### 1.3 インメモリキャッシュ高度化
- [ ] キャッシュ総バイト数上限設定（例: `max_cache_memory_mb = 256`）
- [ ] LRU / W-TinyLFU による自動エビクション実装（メモリ無制限増加の防止）
- [ ] `notify` クレート（macOS `kqueue` / Linux `inotify`）によるファイル & `.rws.toml` 変更のイベント駆動即時無効化
- [ ] キャッシュヒット率・エントリ数・使用メモリ量の内部カウンタ計測

### 1.4 HTTP キャッシュ検証 & Range（部分取得）
- [ ] `Last-Modified` ヘッダー自動生成
- [ ] `If-Modified-Since` / `If-Unmodified-Since` 評価（`304` / `412 Precondition Failed`）
- [ ] `If-Match` / `If-None-Match` の複数 ETag・ワイルドカード `*`・Weak ETag (`W/"..."`) 対応
- [ ] `Accept-Ranges: bytes` ヘッダー付与
- [ ] 単一 `Range: bytes=start-end` / `bytes=start-` / `bytes=-suffix` の `206 Partial Content` 応答
- [ ] マルチレンジ `Range: bytes=0-99, 200-299` の `multipart/byteranges` 応答
- [ ] 範囲外リクエストに対する `416 Range Not Satisfiable` + `Content-Range: bytes */<size>`
- [ ] `If-Range`（ETag / 日時一致時のみ 206、不一致時は 200 全件返却）

### 1.5 コンテンツ圧縮（Gzip / Brotli / Zstd）
- [ ] `Accept-Encoding` の品質値（`q=0.8` 等）と優先順位解析
- [ ] **事前圧縮ファイル配信**: 対象ファイル横に `.zst` / `.br` / `.gz` が存在すれば無圧縮で直接配信
- [ ] 動的オンザフライ圧縮（`flate2` / `brotli` / `zstd`）のストリーミング実装
- [ ] 圧縮対象の制御（MIME タイプホワイトリスト、最小ファイルサイズ `min_length`、圧縮レベル設定）
- [ ] 圧縮レスポンス時の `Vary: Accept-Encoding` 自動付与と ETag の Weak 化（またはエンコーディング別 ETag）
- [ ] 圧縮済みレスポンスのインメモリキャッシュ（エンコーディング別キャッシュキー）

### 1.6 静的配信の細部機能
- [ ] 拡張 MIME データベース（IANA 準拠 + `mime.types` ファイル読み込み + `server.toml` でのカスタム追加）
- [ ] ディレクトリ末尾スラッシュ自動リダイレクト（`/blog` → `301 /blog/`、プロキシ背後のスキーム/ポート維持）
- [ ] インデックスファイル複数候補指定（`index = ["index.html", "index.htm", "index.php"]`）
- [ ] カスタムエラーページ（ステータスコード別ファイル指定・内部フォールバック・デフォルト HTML テンプレート）
- [ ] ディレクトリ一覧表示（Autoindex: HTML / JSON 形式切り替え、ファイルサイズ・更新日時・ソート・隠しファイル除外）
- [ ] シンボリックリンク制御（`disable` / `if_owner` / `allow`）
- [ ] `OPTIONS *` およびリソース単位の `Allow` ヘッダー応答
- [ ] **[追加]** MIME タイプ別の `Expires` / `Cache-Control` 自動付与（Apache `mod_expires`、Nginx `expires`）
- [ ] **[追加]** `Alias`（URL を docroot 外のディレクトリへ割り当て。Apache `Alias`、Nginx `alias`）。`alias` と `location` の組み合わせで起きる定番のパストラバーサル（`/static../`）を構造的に防ぐ
- [ ] **[追加]** URL のスペルミス補正（Apache `mod_speling`：大文字小文字違いや 1 文字違いを `301` で補正）
- [ ] **[追加]** 署名付き・期限付き URL（Nginx `secure_link`：HMAC と有効期限で一時ダウンロードリンクを発行）

---

## Phase 2: セキュリティ堅牢化・TLS (HTTPS)・HTTP/2・HTTP/3

### 2.1 DoS / プロトコル攻撃防御
- [ ] ヘッダー受信タイムアウト（Slowloris 防御）
- [ ] ボディ受信タイムアウト & 最小転送レート制限（Slow POST 防御）
- [ ] 書き込みアイドルタイムアウト（Slow Read 防御）
- [ ] サイズ上限制御: 最大 URI 長（`414`）、最大ヘッダー数・サイズ（`431`）、最大リクエストボディ長（`413`）
- [ ] HTTP Request Smuggling 防御: `Content-Length` と `Transfer-Encoding` の同時指定を厳格拒否（`400`）、複数異なる `Content-Length` 拒否、ヘッダー名の厳格な RFC トークン検証
- [ ] サーバー全体の最大同時接続数制限（セマフォ制御）
- [ ] クライアント IP あたりの最大同時接続数制限（Nginx `limit_conn` 相当）
- [ ] `Server` ヘッダーのバージョン非表示・カスタマイズ設定（`server_tokens = false`）
- [ ] デフォルトセキュリティヘッダープリセット（HSTS / CSP / X-Content-Type-Options / Referrer-Policy）
- [ ] **[追加]** HashDoS 対策：攻撃者が制御できるキー（ヘッダー名、クエリパラメータ、レートリミットのキー）を入れるハッシュマップには、ランダムシード付きのハッシュ関数を使う
- [ ] **[追加]** ReDoS 対策：設定の正規表現は線形時間の `regex` crate を既定にする。後方参照や先読みが必要な場合だけ `fancy-regex` を使い、バックトラック上限を設ける（Phase 8.3 の変換ツールにも影響）
- [ ] **[追加]** 接続ごと・サーバー全体のメモリ上限（ヘッダーバッファ、ボディバッファ、圧縮バッファの合計）と、上限超過時に縮退して動き続ける動作

### 2.2 TLS (HTTPS) 基盤
- [ ] `rustls` + `tokio-rustls` による TLS 1.2 / 1.3 終端
- [ ] **SNI（Server Name Indication）** によるホスト名別の証明書動的選択 & デフォルト証明書フォールバック
- [ ] TLS 暗号スイート・最小バージョン（TLS 1.2 / 1.3）設定
- [ ] セッションチケット / セッションキャッシュによる TLS 再開高速化
- [ ] **OCSP Stapling**（証明書の失効情報を定期キャッシュしてハンドシェイクに添付）
- [ ] HTTP (80) → HTTPS (443) 自動リダイレクト（301/308）
- [ ] 証明書・秘密鍵ファイルの無停止リロード（`ArcSwap<ServerConfig>`）
- [ ] **mTLS（相互 TLS / クライアント証明書認証）**: CA 検証・CRL チェック・証明書 DN 情報のヘッダー転送
- [ ] **[追加]** 耐量子のハイブリッド鍵交換（`X25519MLKEM768`）。主要ブラウザと rustls が既に対応済み
- [ ] **[追加]** 1 ホストに ECDSA と RSA の両方の証明書を持たせ、クライアントに応じて選ぶ
- [ ] **[追加]** セッションチケット鍵の定期ローテーションと、複数インスタンス間での共有（ロードバランサー配下で TLS 再開を効かせる）
- [ ] **[追加]** TLS 証明書圧縮（RFC 8879）、Encrypted Client Hello（ECH）
- [ ] **[追加]** kTLS（Linux カーネル TLS）：HTTPS でも `sendfile` のゼロコピーを効かせる
- [ ] **[追加]** 秘密鍵をメモリ上で扱う際の `zeroize`、鍵ファイルの権限チェック（他ユーザーが読める場合は起動時に警告）

### 2.3 自動 HTTPS（ACME / Let's Encrypt）
- [ ] ACME v2 クライアント実装（Let's Encrypt / ZeroSSL / 自前 Step-CA 対応）
- [ ] `HTTP-01` チャレンジの自動応答（`/.well-known/acme-challenge/` を内部ハンドラで即応）
- [ ] `TLS-ALPN-01` チャレンジ対応（80 番ポート不要で 443 のみで完結）
- [ ] `DNS-01` チャレンジのフック / プラグインインターフェース（ワイルドカード証明書対応）
- [ ] 証明書有効期限監視とバックグラウンド自動更新（期限 30 日前など）
- [ ] 証明書ストレージ永続化（ファイル権限 `0600` 保護）
- [ ] **[追加]** ACME Renewal Information（ARI、RFC 9773）：CA が指示する時期に更新する。Let's Encrypt は証明書の有効期間を段階的に短縮しているため、「期限 30 日前に更新」の固定値は使わない
- [ ] **[追加]** External Account Binding（EAB、ZeroSSL や商用 CA で必要）
- [ ] **[追加]** ステージング環境への切り替え、CA のレートリミットに当たった時のバックオフ、更新失敗時の通知
- [ ] **[追加]** 複数インスタンスで同じドメインを扱う時の、証明書発行の排他ロックと共有ストレージ
- [ ] **[追加]** オンデマンド TLS（Caddy 方式：初回アクセス時に証明書を発行）。悪用を防ぐため、許可ドメインの問い合わせフックを必須にする

### 2.4 HTTP/2 対応
- [ ] TLS ALPN（`h2`, `http/1.1`）ネゴシエーション実装
- [ ] HTTP/2 サーバー統合（`h2` クレートまたは独自フレーム実装、ストリーム多重化・HPACK・フロー制御）
- [ ] 暗号化なし HTTP/2（`h2c` — Prior Knowledge）対応（内部マイクロサービス・gRPC 用）
- [ ] HTTP/2 固有の DoS 対策（Rapid Reset `CVE-2023-44487` 対策: ストリームリセット回数制限、最大同時ストリーム数制限、CONTINUATION フラッド対策）
- [ ] HTTP/1.1 と HTTP/2 で共通の内部 `Request` / `Response` 抽象層への統一（→ 設計は Phase 0.5.3 に前倒し。ここでは H2 の組み込みのみ）
- [ ] **[追加]** Extended CONNECT（RFC 8441）による HTTP/2 上の WebSocket
- [ ] **[追加]** Extensible Priorities（RFC 9218、`Priority` ヘッダー）に基づく送信順制御
- [ ] **[追加]** `SETTINGS`（ウィンドウサイズ、最大フレームサイズ、最大ヘッダーリストサイズ）を設定ファイルで調整できるようにする

### 2.5 HTTP/3 (QUIC) 対応
- [ ] `quinn` + `h3` による UDP リスナー & QUIC 終端
- [ ] 同一ポート（443）での TCP (HTTP/1.1 + HTTP/2) と UDP (HTTP/3) 同時待ち受け
- [ ] `Alt-Svc: h3=":443"; ma=86400` ヘッダー自動付与
- [ ] 0-RTT 接続再開設定（冪等メソッド限定オプション付き）
- [ ] **[追加]** Retry パケットによるアドレス検証（UDP 増幅攻撃対策）
- [ ] **[追加]** UDP の GSO / GRO（Linux）による送受信のバッチ化。これがないと HTTP/3 は HTTP/2 より大幅に遅くなる
- [ ] **[追加]** コネクションマイグレーション（クライアントの IP が変わっても接続を維持）と、複数ワーカー間での QUIC パケットの振り分け
- [ ] **[追加]** HTTP/3 上の WebSocket（RFC 9220）

---

## Phase 3: バーチャルホスト・高度ルーティング・設定システム

### 3.1 バーチャルホスト（マルチドメイン）
- [ ] 複数 `listen` アドレス・ポート（IPv4 / IPv6 デュアルスタック、ポート単位の HTTP/HTTPS 指定）
- [ ] `Host` ヘッダーマッチング: 完全一致 → 前方ワイルドカード（`*.example.com`）→ 後方ワイルドカード（`www.example.*`）→ 正規表現 → `default_server`
- [ ] リクエストの `Host` と TLS SNI の不一致検知（ドメインフロンティング対策オプション）

### 3.2 ロケーションルーティング & `try_files`
- [ ] ロケーションマッチ優先順位エンジン（Nginx 互換）:
  1. 完全一致（`exact` / `=`）
  2. 優先前方一致（`prefix_stop` / `^~`）
  3. 正規表現（`regex` / `~` 大文字小文字区別、`regex_ci` / `~*` 無視、定義順評価）
  4. 最長前方一致（`prefix`）
- [ ] **`try_files` 実装**: 候補パスを順に確認し、存在すれば配信、なければフォールバックパス（SPA の `/index.html` や `@named_location`）やステータスコード（`=404`）を返す
- [ ] 名前付きロケーション（`@fallback`, `@backend`）による内部ディスパッチ
- [ ] **[追加]** 内部専用ロケーション（Nginx `internal`：外部から直接アクセスできず、`X-Accel-Redirect` や `error_page` からのみ到達できる）
- [ ] **[追加]** ロケーション内のメソッド制限（Nginx `limit_except`、Apache `<Limit>` / `<LimitExcept>`）
- [ ] **[追加]** 条件式による設定の切り替え（Apache `<If>` / `<ElseIf>` / `<Else>`）。Nginx の `if` が抱える落とし穴（"If is Evil"）を持ち込まない設計にする
- [ ] **[追加]** Unix ドメインソケットでの待ち受け（前段に別のプロキシを置く構成向け）

### 3.3 URL リライト & リダイレクト（Apache `mod_rewrite` / Nginx `rewrite` 相当）
- [ ] 正規表現ベースのリライトエンジン（キャプチャグループ `$1`, `$2` 展開）
- [ ] 動作フラグ: `last`（再ルーティング）、`break`（現ロケーションで終了）、`redirect`（302）、`permanent`（301）、`307`/`308`
- [ ] 条件付きリライト（`RewriteCond` 相当: ヘッダー・クエリ文字列・クライアント IP・ファイル存在有無・スキーム条件）
- [ ] クエリ文字列マージ制御（`QSA` / `QSD` 相当）

### 3.4 設定アーキテクチャ
- [ ] 分割読み込み（`include = ["conf.d/*.toml", "sites-enabled/*.toml"]`、glob 展開・循環 include 検知）
- [ ] 変数展開システム（`$host`, `$uri`, `$args`, `$remote_addr`, `$scheme`, `$request_id`, `$http_<name>`, 環境変数 `${ENV_VAR}`）
- [ ] マップテーブル機能（Nginx `map` 相当 — 変数から別の変数へ O(1) ルックアップ）
- [ ] **[追加]** IP / CIDR から変数へのマッピング（Nginx `geo`。GeoIP データベースとは別物で、社内ネットワーク判定などに使う）
- [ ] **[追加]** A/B テスト用の割合分岐（Nginx `split_clients`）
- [ ] **[追加]** リクエスト属性による環境変数の設定（Apache `SetEnvIf` / `BrowserMatch`）
- [ ] **[追加]** 設定の JSON Schema 出力（エディタでの補完と検証用）と、設定フォーマットのバージョン番号・自動マイグレーション
- [ ] 詳細なエラー位置（ファイル名・行番号・項目名）を出す設定スキーマバリデータ

---

## Phase 4: HTTP リバースプロキシ・ロードバランサー・リアルタイム通信

### 4.1 HTTP リバースプロキシ本体
- [ ] 非同期アップストリーム HTTP/1.1 & HTTP/2（`h2c` / TLS）クライアント
- [ ] **アップストリーム接続プール**: Keep-Alive 接続の再利用、最大アイドル接続数、アイドルタイムアウト
- [ ] リクエスト & レスポンスの完全ストリーミング転送（大容量アップロード/ダウンロード対応、バッファリング ON/OFF 切替）
- [ ] パス書き換え（`proxy_pass` の末尾スラッシュ仕様・`strip_prefix` 設定）
- [ ] 転送ヘッダー制御:
  - `X-Forwarded-For`, `X-Forwarded-Proto`, `X-Forwarded-Host`, `X-Forwarded-Port`, `X-Real-IP`, RFC 7239 `Forwarded`
  - **信頼できるプロキシ CIDR（`trusted_proxies`）**: 信頼外クライアントからの `X-Forwarded-For` 偽装を破棄
  - 任意のアップストリーム送信ヘッダー追加/上書き/削除 & クライアント返却ヘッダー加工
- [ ] タイムアウト分離: `connect_timeout`, `send_timeout`, `read_timeout`
- [ ] エラーマッピング（接続拒否 → `502 Bad Gateway`、応答タイムアウト → `504 Gateway Timeout`、利用可能バックエンドなし → `503 Service Unavailable`）
- [ ] `proxy_intercept_errors`（バックエンドの 5xx をサーバー側のカスタムエラーページに差し替え）
- [ ] **[追加]** ホップバイホップヘッダーの除去（`Connection` と、そこに列挙されたヘッダー、`Keep-Alive`、`TE`、`Trailer`、`Upgrade`、`Proxy-*`）と `Via` ヘッダーの付与。漏れるとリクエストスマグリングの原因になる
- [ ] **[追加]** バックエンドが返す `Location` / `Refresh` ヘッダーの書き換え（Nginx `proxy_redirect`、Apache `ProxyPassReverse`）
- [ ] **[追加]** `Set-Cookie` の `Domain` / `Path` の書き換え（Nginx `proxy_cookie_domain` / `proxy_cookie_path`）
- [ ] **[追加]** バックエンドへの TLS 接続：証明書検証、SNI 送信、クライアント証明書（mTLS）の提示。既定は「検証する」
- [ ] **[追加]** 大きなリクエスト / レスポンスボディをディスクの一時ファイルにバッファする（Nginx `client_body_temp_path` / `proxy_temp_path`）。遅いクライアントからバックエンドを守る
- [ ] **[追加]** リクエストのミラーリング（Nginx `mirror`：本番トラフィックの複製を検証環境に送る）
- [ ] **[追加]** プロキシした HTML 内のリンク書き換え（Apache `mod_proxy_html`）

### 4.2 ロードバランサー & 耐障害性
- [ ] アップストリームグループ定義（複数バックエンド登録・`backup` / `down` フラグ）
- [ ] 分散アルゴリズム:
  - Round-Robin（単純ラウンドロビン）
  - Smooth Weighted Round-Robin（Nginx 同等の平滑重み付き）
  - Least Connections（最小アクティブ接続数）
  - IP Hash / 一貫性ハッシュ（`Consistent Hash` — キー指定でキャッシュ効率最大化）
  - Random with Two Choices（P2C — 高負荷時の分散最適化）
- [ ] **パッシブヘルスチェック**: `max_fails` 回連続失敗で `fail_timeout` 秒間切り離し
- [ ] **アクティブヘルスチェック**: バックグラウンド定期 HTTP GET / TCP 接続プローブ（期待ステータス・応答ボディ検証）
- [ ] 自動リトライ（`proxy_next_upstream`: 接続エラー・タイムアウト・502/503/504 時に別バックエンドへ再試行、非冪等メソッド保護設定）
- [ ] サーキットブレーカー & スロースタート（復帰直後のバックエンドへ段階的にトラフィックを戻す）
- [ ] 動的 DNS 再解決（Kubernetes / AWS ELB 等で IP が変わるアップストリームの TTL ベース再解決）
- [ ] **[追加]** スティッキーセッション（Cookie またはヘッダーで同じバックエンドに固定。Apache `stickysession`）
- [ ] **[追加]** サービスディスカバリ：DNS SRV、Consul、Kubernetes EndpointSlice からのバックエンド一覧の自動更新
- [ ] **[追加]** 再起動なしでバックエンドを追加・削除・切り離しする管理 API（Apache `balancer-manager`、NGINX Plus の API 相当。Phase 7.5 の管理 API に統合）
- [ ] **[追加]** 複数ワーカー間でのバックエンド状態（失敗回数、接続数）の共有。共有しないと Least Connections やパッシブヘルスチェックがワーカーごとにずれる

### 4.3 リアルタイム通信（WebSocket / SSE / gRPC）
- [ ] **WebSocket プロキシ**: `Upgrade: websocket` & `Connection: Upgrade` 検知 → `101 Switching Protocols` 後の双方向ゼロコピー TCP トンネリング
- [ ] WebSocket 専用の長時間アイドルタイムアウト & Ping/Pong 維持
- [ ] **SSE（Server-Sent Events）対応**: レスポンスバッファリング自動無効化・即座の `flush`・圧縮バイパス
- [ ] **gRPC / gRPC-Web プロキシ**: HTTP/2 ストリーム双方向中継 & トレーラー（`grpc-status`, `grpc-message`）の完全透過

### 4.4 リバースプロキシキャッシュ（Nginx `proxy_cache` 相当）
- [ ] キャッシュキー生成テンプレート（`$scheme$host$request_uri` 等カスタマイズ可能）
- [ ] `Cache-Control`（`max-age`, `s-maxage`, `no-cache`, `no-store`, `private`）・`Expires`・`Vary` 準拠
- [ ] メモリ＋ディスクの 2 階層キャッシュストレージ & 最大容量管理
- [ ] **Cache Stampede（Thundering Herd）防御**: 同一キーの同時ミス時に 1 リクエストだけバックエンドへ送り他を合流（`proxy_cache_lock`）
- [ ] `stale-while-revalidate` & `stale-if-error`（バックエンド障害時に古いキャッシュを返して無停止維持）
- [ ] 条件付き再検証（`proxy_cache_revalidate` — バックエンドへ `If-None-Match` 送信）
- [ ] キャッシュ状態デバッグヘッダー（`X-Cache-Status: HIT | MISS | BYPASS | STALE | EXPIRED`）
- [ ] キャッシュパージ API / CLI（特定 URL・プレフィックスの即時削除）
- [ ] **[追加]** タグ単位のパージ（バックエンドが返す `Surrogate-Key` / `Cache-Tag` ヘッダーでまとめて削除）
- [ ] **[追加]** 大きなファイルをバイト範囲ごとに分割してキャッシュ（Nginx `slice`）
- [ ] **[追加]** FastCGI / uWSGI レスポンスのキャッシュ（Nginx `fastcgi_cache`。WordPress の高速化で定番）
- [ ] **[追加]** キャッシュキーの正規化（クエリパラメータの並べ替え、`utm_*` などのトラッキング用パラメータの除外）

---

## Phase 5: L4（TCP/UDP）プロキシ & 動的アプリゲートウェイ

Nginx の `stream` モジュールと、Apache/Nginx が支える動的アプリ連携プロトコルを網羅する。

### 5.1 レイヤー4（TCP / UDP）プロキシ（Nginx `ngx_stream` 相当）
- [ ] 汎用 TCP リバースプロキシ & ロードバランサー（DB / Redis / SMTP / SSH 等の前段）
- [ ] 汎用 UDP プロキシ（DNS / ゲーム / Syslog 等のセッション追跡・タイムアウト付き転送）
- [ ] **TLS パススルー & SNI ルーティング**: 復号せずに ClientHello の SNI だけ読んでバックエンド振り分け
- [ ] **PROXY Protocol v1 / v2** の受信（AWS NLB 等の背後で実 IP 復元）およびバックエンドへの送信

### 5.2 動的アプリプロトコル & Sendfile 委譲
- [ ] **Unix Domain Socket (UDS)** アップストリーム対応（`unix:/run/app.sock`）
- [ ] **FastCGI クライアント実装**（PHP-FPM 等をそのまま稼働可能: `FCGI_BEGIN_REQUEST`, `FCGI_PARAMS`, `FCGI_STDIN`, `FCGI_STDOUT`, `FCGI_STDERR`、Keep-Alive 多重化対応）
- [ ] **uWSGI プロトコルクライアント**（Python アプリ連携）
- [ ] **SCGI クライアント**
- [ ] **CGI 実行エンジン**（Apache `mod_cgi` 互換、タイムアウト・環境変数・プロセス数上限付き）
- [ ] **AJP 1.3 プロキシ**（Apache `mod_proxy_ajp` 互換、Java / Tomcat 連携）
- [ ] **アプリ委譲ファイル配信（`X-Accel-Redirect` / `X-Sendfile`）**: バックエンドが認証後に内部パスをヘッダー返却し、実ファイルの高速配信（Range 含む）を RustHTTPd が引き継ぐ機能
- [ ] **[追加]** CGI / FastCGI を vhost ごとに別ユーザーで実行（Apache `suexec`、mpm-itk 相当）。共有ホスティングで利用者同士のファイルを読めなくするために必要
- [ ] **[追加]** PHP-FPM プールの自動起動・監視（任意。Apache + `mod_php` からの移行時に「別プロセスの管理が増える」手間を減らす）

### 5.3 メールプロキシ（**[追加]** Nginx `mail` 相当。冒頭のスコープ判断次第）
- [ ] SMTP / IMAP / POP3 プロキシと STARTTLS 終端
- [ ] 外部 HTTP 認証サーバーによるバックエンド振り分け（Nginx `auth_http`）

---

## Phase 6: Apache を超える動的設定（`.rws.toml`）・認証・コンテンツ機能

### 6.1 `.rws.toml`（モダン `.htaccess`）機能完全化
- [ ] 親ディレクトリからの設定継承・上書きルール（`inherit = true/false`）
- [ ] パス/拡張子マッチのサブセクション（Apache `<FilesMatch>` 相当）
- [ ] カスタムエラーページ（ディレクトリ単位の上書き）
- [ ] ディレクトリ単位の URL リライト・リダイレクト・`try_files`
- [ ] ディレクトリ単位の MIME 追加・強制ダウンロード（`Content-Disposition`）
- [ ] サーバー管理者による上書き許可範囲制御（Apache `AllowOverride Headers Auth Redirect ...` 相当の粒度制御）

### 6.2 認証・認可（Apache `mod_auth*` + Nginx `auth_*`）
- [ ] **IP アクセス制御**: `allow` / `deny` の IPv4・IPv6 CIDR 評価（`satisfy any | all` 対応）
- [ ] **Basic 認証**: `htpasswd` ファイル互換（bcrypt / Argon2 / APR1-MD5 / SHA 検証）
- [ ] **Digest 認証**: `htdigest` 互換、nonce 管理・リプレイ防止
- [ ] **サブリクエスト認証（Nginx `auth_request` 相当）**: 認証サーバーへ内部リクエストを送り 2xx なら許可、401/403 なら拒否、認証サーバーからのヘッダー（`X-Auth-User` 等）を後段へ引き継ぎ
- [ ] **JWT 検証ミドルウェア**: JWKS（リモート公開鍵キャッシュ）による Bearer トークン検証 & クレームのヘッダー注入
- [ ] **CORS ミドルウェア**: `Origin` 検証・`OPTIONS` プリフライト自動応答・`Credentials`・`Max-Age`
- [ ] **[追加]** LDAP / Active Directory 認証（Apache `mod_authnz_ldap`）。社内システムで Apache が使われ続ける主な理由の 1 つ
- [ ] **[追加]** OpenID Connect / OAuth 2.0 のリライングパーティ（Apache `mod_auth_openidc`、oauth2-proxy 相当）：ログイン画面へのリダイレクト、コールバック処理、セッション Cookie 発行
- [ ] **[追加]** フォーム認証とセッション管理（Apache `mod_auth_form` / `mod_session`）
- [ ] **[追加]** Kerberos / SPNEGO による Windows 統合認証（任意。企業内イントラ向け）
- [ ] **[追加]** 認証の失敗回数に応じた一時ブロック（fail2ban 相当の組み込み機能）

### 6.3 コンテンツ変換 & Apache/Nginx 特殊モジュール互換
- [ ] **WebDAV サーバー**（Apache `mod_dav` 互換: `PROPFIND`, `PROPPATCH`, `MKCOL`, `COPY`, `MOVE`, `DELETE`, `PUT`, `LOCK`, `UNLOCK`）
- [ ] **SSI（Server Side Includes）**: `<!--#include virtual="..."-->`, `<!--#echo var="..."-->`, 条件分岐
- [ ] **レスポンス本文置換（Nginx `sub_filter` / Apache `mod_substitute`）**: HTML/CSS/JS のストリーミング文字列・正規表現置換
- [ ] **コンテントネゴシエーション（Apache `MultiViews`）**: `Accept-Language` / `Accept` に基づく最適バリアント自動選択
- [ ] **ユーザーホームディレクトリ配信（Apache `mod_userdir`）**: `/~username/` マッピング
- [ ] **GeoIP2 / MaxMind DB 連携**: クライアント IP から国コード・ASN を変数展開（国別アクセス制御・ログ記録）
- [ ] **帯域幅制限（Nginx `limit_rate` / `limit_rate_after`）**: 接続単位の送信バイト/秒スロットリング
- [ ] **[追加]** 画像のリサイズ・変換（Nginx `image_filter`、WebP / AVIF への自動変換）。任意
- [ ] **[追加]** レスポンスの前後へのコンテンツ追加（Nginx `addition`）
- [ ] **[追加]** 圧縮されたリクエストボディの展開（Apache `mod_deflate` の入力フィルタ）。展開後サイズの上限を設けて圧縮爆弾を防ぐ

---

## Phase 7: 拡張プラグイン基盤・レートリミット・WAF

### 7.1 ミドルウェア / フックアーキテクチャ
- [ ] 統一ミドルウェアトレイト定義と実行パイプライン:
  `on_accept` → `on_tls_handshake` → `on_request_headers` → `on_route` → `on_upstream_request` → `on_response_headers` → `on_response_body` → `on_log`
- [ ] ルート・バーチャルホスト単位でのミドルウェア組み合わせと実行順序制御
- [ ] リクエストトレーシング用一意 ID（`X-Request-Id` / W3C `traceparent`）自動生成・伝搬

### 7.2 レートリミット & トラフィック制御
- [ ] メモリ効率の高いレートリミッター（Token Bucket / Leaky Bucket / Sliding Window）
- [ ] キー指定の柔軟化（IP、CIDR、API Key ヘッダー、JWT Subject、ルート単位）
- [ ] バースト許容 & 遅延処理（Nginx `limit_req burst=... nodelay|delay=...` 相当）
- [ ] 制限超過時の `429 Too Many Requests` + `Retry-After` / `RateLimit-*` 標準ヘッダー返却
- [ ] 複数インスタンス間での分散レートリミット用バックエンド（Redis 連携オプション）

### 7.3 WAF（Web Application Firewall）
- [ ] ルールエンジン基盤（リクエストライン・ヘッダー・クエリ・ボディ検査）
- [ ] 基本防御ルールセット（SQLi / XSS / パストラバーサル / コマンドインジェクション / 悪性ボット UA）
- [ ] **OWASP Core Rule Set (CRS) / SecLang サブセット互換** または Coraza 相当ルール読み込み
- [ ] 動作モード切替（`detect_only` ログのみ / `block` 遮断）とルール単位の除外設定

### 7.4 サンドボックス動的プラグイン（Apache モジュール / OpenResty 代替）
- [ ] **WebAssembly (Wasm / Proxy-Wasm ABI) プラグインランタイム**（`wasmtime` — サーバーをクラッシュさせずに任意言語で拡張可能）
- [ ] **組み込み軽量スクリプト（Lua / Rhai）**による設定内カスタムルーティング・ヘッダー加工・認証ロジック
- [ ] プラグインごとの実行時間・メモリ上限サンドボックス制御
- [ ] **[追加]** Rust ネイティブのプラグイン API（コンパイル時に組み込む Cargo feature 方式）。Wasm より高速で、公式機能もこの API で実装すれば API の使い勝手を自分で検証できる
- [ ] **[追加]** プラグイン API のバージョン管理と互換性ポリシー

### 7.5 管理 API & 共有状態（**[追加]**）
- [ ] 認証付き REST 管理 API（Caddy Admin API 方式）：設定の取得・差し替え、vhost / バックエンドの追加と削除、キャッシュパージ、証明書の状態確認
- [ ] 管理 API は既定で無効にし、有効にする場合も UDS または localhost 限定で待ち受ける
- [ ] ワーカー間・インスタンス間で共有するキーバリューストア（NGINX Plus `keyval` / `zone_sync` 相当）：レートリミットのカウンタ、ブロックリスト、セッションの共有に使う

---

## Phase 8: 付属 CLI ツール群 & 移行支援ツール

Apache や Nginx に付属・標準採用されている周辺ツールを同梱し、運用者の乗り換えコストを最小化する。

### 8.1 サーバー管理 CLI（`rwsctl` / サブコマンド統合）
- [ ] `rust_webserver -t` / `--test`: 設定ファイルの構文・パス・証明書・ポート重複チェック（`nginx -t` / `apachectl configtest` 相当）
- [ ] `rust_webserver -T` / `--dump-config`: 全 `include` を展開した最終設定のダンプ出力（`nginx -T` 相当）
- [ ] `rust_webserver -V`: バージョン・有効機能フラグ・ビルド情報表示（`nginx -V` / `httpd -V` 相当）
- [ ] `rust_webserver -s reload|stop|quit|reopen`: PID ファイル経由のシグナル送信ラッパー（`nginx -s` 相当）
- [ ] **サイト・モジュール管理サブコマンド**（Debian 系 Apache の `a2ensite` / `a2dissite` / `a2enmod` / `a2dismod` 相当）:
  - `rwsctl site enable <name>` / `disable <name>` / `list`
  - `rwsctl cache purge <url|prefix>`（稼働中サーバーのキャッシュ削除）
  - `rwsctl status`（稼働状況・接続数・アップストリーム健全性の端末表示）

### 8.2 認証ファイル管理ツール（Apache `htpasswd` / `htdigest` 代替）
- [ ] `rws-passwd`（`htpasswd` 互換 CLI）: ユーザー作成・更新・削除・検証（Argon2id / bcrypt / APR1 出力対応）
- [ ] `rws-digest`（`htdigest` 互換 CLI）: Realm 指定での Digest 認証ファイル生成・更新

### 8.3 既存サーバーからの自動移行ツール（差別化キラー機能）
- [ ] **`.htaccess` → `.rws.toml` コンバータ CLI**: Apache の主要ディレクティブ（`Header`, `Redirect`, `RewriteRule`, `RewriteCond`, `Require`, `ErrorDocument`, `Options`, `AuthType`）を解析し `.rws.toml` を生成（未対応行はコメント付き警告）
- [ ] **`nginx.conf` → `server.toml` コンバータ CLI**: `server`, `listen`, `server_name`, `root`, `location`, `proxy_pass`, `upstream`, `try_files`, `return`, `add_header` を自動変換
- [ ] **Apache `httpd.conf` / `VirtualHost` → `server.toml` コンバータ CLI**
- [ ] **[追加]** 正規表現の方言の違いへの対処：Apache / Nginx は PCRE だが、Rust の `regex` crate は後方参照と先読み / 後読みに対応していない。変換時に該当する `RewriteRule` を検出し、書き換え案を出すか `fancy-regex` 指定に切り替える
- [ ] **[追加]** WordPress / Laravel / Drupal / Nextcloud などでよく使われる `.htaccess` を変換テストのサンプルとして集め、変換後の挙動が一致することを自動検証する
- [ ] **[追加]** 移行前後の挙動比較ツール：同じリクエスト群を旧サーバーと RustHTTPd の両方に送り、ステータス・ヘッダー・本文の差分を報告する

### 8.4 付属ベンチマーク & ログ解析ツール（Apache `ab` / `rotatelogs` / `logresolve` 代替）
- [ ] `bench` バイナリ拡張（[src/bin/bench.rs](src/bin/bench.rs)）: HTTPS (TLS) 対応、HTTP/2 対応、POST ボディ送信、カスタムヘッダー、出力フォーマット（表・JSON・CSV）
- [ ] `rws-logrotate` / 組み込み自動ローテーション（日付別・サイズ別ローテーション + gzip 圧縮 + 保持世代管理 — Apache `rotatelogs` 相当）
- [ ] リアルタイムログビューア / アクセス集計ミニ CLI（トップ URL・ステータス内訳・レイテンシ集計）

---

## Phase 9: 本番運用性・可観測性・ゼロダウンタイム・配布パッケージ

### 9.1 高性能ログ基盤
- [ ] 非同期ロックフリーチャネル + バッファリング書き込みによるアクセスログ（I/O がリクエスト処理をブロックしない設計）
- [ ] ログフォーマット切替: Apache Combined / Nginx 互換 / 構造化 JSON / カスタム変数フォーマット
- [ ] 条件付きロギング（ヘルスチェック `/healthz` や 2xx 静的アセットのログ除外）
- [ ] エラーログレベル制御（`trace`, `debug`, `info`, `warn`, `error`）& `syslog` / `journald` 出力対応
- [ ] `SIGUSR1` によるログファイル無停止再オープン（`logrotate` 連携）

### 9.2 メトリクス・監視・トレーシング
- [ ] **リアルタイムステータス画面**（Apache `mod_status` / Nginx `stub_status` 相当、管理専用ポートまたは IP 制限付き）
- [ ] **Prometheus `/metrics` エンドポイント**:
  - 総リクエスト数（ルート・メソッド・ステータス別）
  - レイテンシヒストグラム（全体 & アップストリーム別）
  - アクティブ接続数・Keep-Alive 接続数・総バイト送受信量
  - キャッシュヒット/ミス/エビクション数
  - アップストリーム健全性・エラー数・プロセス RSS/FD 数
- [ ] **OpenTelemetry (OTLP)** 分散トレーシング出力（`traceparent` 抽出・スパン送信）
- [ ] 自身のヘルスチェック用内部エンドポイント（`/__healthz`, `/__readyz`）

### 9.3 ゼロダウンタイム運用 & OS 統合
- [ ] **グレースフルシャットダウン（`SIGTERM` / `SIGINT`）**: 新規 accept 停止 → Keep-Alive 待機接続を即閉鎖 → 処理中リクエスト完了待ち → グレース期限超過で強制終了
- [ ] **無停止設定リロード（`SIGHUP`）**: 新設定ロード＆全検証 → 成功時のみ `ArcSwap` でリスナー/ルーティング/TLS/アップストリームをアトミック切替（失敗時は旧設定継続）
- [ ] **ゼロダウンタイムバイナリ更新**: `SO_REUSEPORT` または親→子プロセスへのリスナー FD 引き継ぎ（`LISTEN_FDS` / Unix ソケット `SCM_RIGHTS`）による無停止アップグレード
- [ ] **特権ポート（80/443）バインド後の権限降格**: root でソケットバインド後に指定ユーザー/グループ（例: `www-data`）へ `setgid`/`setuid`
- [ ] OS ファイルディスクリプタ上限（`RLIMIT_NOFILE`）自動引き上げ & 起動時警告
- [ ] CPU コア数自動検出（`workers = "auto"`）& オプションの CPU アフィニティピンニング（Linux）
- [ ] **[追加]** OS のサンドボックス機能でプロセスの権限を絞る：Linux の `seccomp` / `landlock`、OpenBSD の `pledge` / `unveil`。docroot 以外のファイルを読めないようにする
- [ ] **[追加]** cgroup / コンテナ環境での CPU・メモリ上限の検出（コンテナ内で全ホストのコア数分のワーカーを起動してしまう問題への対策）
- [ ] **[追加]** クラッシュ時の診断情報：panic 時のバックトレース記録、リリースビルドでの分離デバッグシンボル配布

### 9.5 性能チューニング（**[追加]**）
- [ ] LTO / `codegen-units = 1` / PGO（プロファイルに基づく最適化）でのリリースビルド
- [ ] プロファイリング手順の整備（`perf` + flamegraph、macOS Instruments、`tokio-console`）
- [ ] Linux での `SO_REUSEPORT` によるワーカーごとの accept 分散、BPF による振り分け（任意）

### 9.4 配布・インフラテンプレート
- [ ] `systemd` サービスユニット（`Type=notify`, `ExecReload`, `AmbientCapabilities=CAP_NET_BIND_SERVICE`, サンドボックス硬化設定）
- [ ] macOS `launchd` plist & Homebrew Formula
- [ ] マルチアーキテクチャ公式 Docker イメージ（`linux/amd64`, `linux/arm64`、`scratch`/`distroless` ベース数 MB）
- [ ] `logrotate.d/rust_webserver` 設定テンプレート
- [ ] SELinux / AppArmor ポリシーテンプレート
- [ ] Kubernetes Ingress Controller / Gateway API アダプタ（将来拡張）

---

## Phase 10: テスト・セキュリティ検証・継続的ベンチマーク

### 10.1 自動テスト網羅
- [ ] ユニットテスト: HTTP パーサー、パス正規化、MIME、ETag、Range 計算、`.rws.toml` マージ、ルーティング優先度、リライト、ロードバランサーアルゴリズム
- [ ] 結合テスト: 実際にサーバーを起動し HTTP/1.1, HTTP/2, HTTP/3, TLS, 圧縮, Range, VHost, リバースプロキシ, WebSocket, SSE, FastCGI, 認証, レートリミット, `SIGHUP` リロード, グレースフルシャットダウンを E2E 検証
- [ ] リグレッションテスト: Apache/Nginx と挙動差が出やすいエッジケース（末尾スラッシュ、エンコード文字 `%2F` / `%2e%2e`、空ボディ、巨大ヘッダー）

### 10.2 セキュリティ・プロトコル準拠テスト
- [ ] **ファジング（`cargo-fuzz` / libFuzzer）**: HTTP/1.1 パーサー、URL デコーダー、Range パーサー、`.rws.toml` パーサー、FastCGI デコーダーのパニック・無限ループ・メモリ爆増検証
- [ ] HTTP/2 準拠テストスイート（`h2spec`）全項目パス
- [ ] HTTP Request Smuggling テストスイート（CL.TE / TE.CL / TE.TE 各種パターン）全拒否確認
- [ ] TLS 設定検証（SSL Labs 相当の暗号強度・プロトコルチェック）
- [ ] **[追加]** `testssl.sh` による TLS 設定の自動チェック、HTTP/3 準拠テスト（`h3spec`）
- [ ] **[追加]** WebSocket 準拠テスト（Autobahn TestSuite）
- [ ] **[追加]** HTTP キャッシュ準拠テスト（cache-tests.fyi のテストスイート）を Phase 4.4 のプロキシキャッシュに対して実行
- [ ] **[追加]** プロパティベーステスト（`proptest`：パス正規化と Range 計算が任意の入力で不変条件を満たすか）
- [ ] **[追加]** 並行処理のテスト（`loom`）、`unsafe` を含むコードの `miri` 実行

### 10.4 Apache / Nginx との互換性の実証（**[追加]** 「完全代替」を名乗るための必須項目）
- [ ] **nginx-tests**（Nginx 公式の Perl テストスイート）を RustHTTPd 向けに動かすアダプタを作り、対応機能の合格率を公開する
- [ ] **Apache httpd-test**（Apache 公式の Perl テストフレームワーク）を同様に動かす
- [ ] 差分テスト：同じ設定・同じリクエストを Nginx / Apache / RustHTTPd に送り、レスポンスの違いを自動検出する（Phase 8.3 の比較ツールを流用）
- [ ] カオステスト：バックエンドの停止・遅延・途中切断、ディスクフル、FD 枯渇、証明書の期限切れを意図的に起こして挙動を確認する

### 10.3 耐久・性能ベンチマーク（CI 定点観測）
- [ ] 24 時間ソークテスト: 継続負荷下で RSS メモリ・FD 数・Tokio タスク数が単調増加しないこと（リークゼロ）を自動検証
- [ ] 拡張ベンチマークスイート（vs Nginx / Apache 2.4 / Caddy）:
  - 小ファイル静的配信（1KB）
  - 大ファイルストリーミング配信（10MB / 100MB）
  - 圧縮配信（動的 / 事前圧縮 Brotli・Gzip）
  - TLS 1.3 + HTTP/2 多重化配信
  - HTTP リバースプロキシ（ローカルバックエンド経由）
  - WebSocket 大量同時接続（10,000 接続ファンアウト）
  - `.rws.toml` 多階層（5 階層）vs Apache `.htaccess` 多階層
- [ ] GitHub Actions CI: テスト + Clippy + `cargo audit`（脆弱性監査）+ リリースビルド + 自動ベンチマーク回帰チェック
- [ ] **[追加]** ベンチマークは Linux の専用マシンで、負荷生成側を別マシンにして実行する（Phase 0.5.2 の方針を CI に固定）
- [ ] **[追加]** テストは Phase 10 で最後にまとめて書くのではなく、各フェーズの完了条件に含める

---

## Phase 11: プロジェクト運営・ドキュメント・サプライチェーン（**[追加]**）

Nginx / Apache を置き換える側には、コードと同じくらい「信頼して使える体制」が求められる。

### 11.1 セキュリティ対応体制
- [ ] `SECURITY.md`（脆弱性の非公開報告窓口、対応期限の目安）
- [ ] CVE の採番と修正版リリースの手順、セキュリティアドバイザリの公開
- [ ] `unsafe` の使用方針（原則 `#![forbid(unsafe_code)]`、例外はモジュールを限定してレビュー必須）

### 11.2 サプライチェーン
- [ ] `cargo-deny`（ライセンス・重複依存・禁止 crate のチェック）と `cargo-vet`（依存 crate の監査記録）
- [ ] SBOM（CycloneDX / SPDX）の生成とリリースへの添付
- [ ] リリースバイナリの署名（Sigstore / minisign）と再現可能ビルド
- [ ] MSRV（サポートする最低 Rust バージョン）の方針

### 11.3 リリースと配布
- [ ] ライセンスの決定（Rust エコシステムでは MIT / Apache-2.0 のデュアルライセンスが一般的）
- [ ] セマンティックバージョニング、CHANGELOG、設定フォーマットの互換性保証期間と LTS 方針
- [ ] Linux ディストリ向けパッケージ（`.deb` / `.rpm`、AUR、Nix）。Phase 9.4 の Homebrew / Docker に加えて

### 11.4 ドキュメント
- [ ] 全設定項目のリファレンス（`server.toml` / `.rws.toml` から自動生成し、実装と記述がずれないようにする）
- [ ] 移行ガイド：「Nginx のこの設定は RustHTTPd ではこう書く」「Apache のこのディレクティブはこう書く」の対応表
- [ ] 用途別のクイックスタート（静的サイト、WordPress、SPA + API、リバースプロキシ）
- [ ] ベンチマーク結果と計測方法の公開（再現手順付き）
