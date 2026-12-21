#!/usr/bin/env python3
"""
Fair multi-server benchmark harness comparing:
  1. RustHTTPd (this project, with .rws.toml enabled)
  2. Nginx (4 workers, kqueue, sendfile, open_file_cache)
  3. Apache 2.4 (mpm_event, AllowOverride None)
  4. Apache 2.4 + .htaccess (mpm_event, AllowOverride All — per-dir config comparison)

Measures throughput (req/s), latency (avg/p50/p95/p99), RSS memory (idle & peak/avg under load),
and total CPU usage across the entire server process tree.
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import threading
import time
import urllib.request
from pathlib import Path

ROOT_DIR = Path(__file__).resolve().parent.parent
TMP_DIR = Path("/tmp/rws_bench")
SITE_SRC = ROOT_DIR / "site"
SITE_TMP = TMP_DIR / "site"
BENCH_BIN = ROOT_DIR / "target/release/bench"
RUST_BIN = ROOT_DIR / "target/release/rust_webserver"

SCENARIOS = [
    {"id": "ka_c64", "name": "Keep-Alive (64 conn)", "connections": 64, "duration": 8, "warmup": 2, "close": False},
    {"id": "ka_c256", "name": "Keep-Alive (256 conn)", "connections": 256, "duration": 8, "warmup": 2, "close": False},
    {"id": "close_c32", "name": "No Keep-Alive (32 conn)", "connections": 32, "duration": 6, "warmup": 1, "close": True},
]


def setup_tmp_dir():
    if TMP_DIR.exists():
        shutil.rmtree(TMP_DIR)
    TMP_DIR.mkdir(parents=True)
    shutil.copytree(SITE_SRC, SITE_TMP)
    for sub in ["nginx_body", "nginx_proxy", "nginx_fastcgi", "nginx_uwsgi", "nginx_scgi"]:
        (TMP_DIR / sub).mkdir(parents=True, exist_ok=True)


def write_apache_conf(path: Path, port: int, pidfile: Path, allow_override: bool):
    override = "All" if allow_override else "None"
    conf = f"""ServerRoot "/usr"
PidFile "{pidfile}"
Listen 127.0.0.1:{port}
ServerName 127.0.0.1

LoadModule mpm_event_module libexec/apache2/mod_mpm_event.so
LoadModule authz_core_module libexec/apache2/mod_authz_core.so
LoadModule dir_module libexec/apache2/mod_dir.so
LoadModule mime_module libexec/apache2/mod_mime.so
LoadModule unixd_module libexec/apache2/mod_unixd.so
LoadModule headers_module libexec/apache2/mod_headers.so

<IfModule mpm_event_module>
    ServerLimit             4
    StartServers            4
    MinSpareThreads        64
    MaxSpareThreads       256
    ThreadsPerChild        64
    MaxRequestWorkers     256
    MaxConnectionsPerChild  0
</IfModule>

KeepAlive On
MaxKeepAliveRequests 10000
KeepAliveTimeout 65
Timeout 60

TypesConfig /private/etc/apache2/mime.types
DirectoryIndex index.html

ErrorLog "{TMP_DIR}/apache_{port}_error.log"
LogLevel warn

DocumentRoot "{SITE_TMP}"
<Directory "{SITE_TMP}">
    Options None
    AllowOverride {override}
    Require all granted
</Directory>
"""
    path.write_text(conf, encoding="utf-8")


def write_htaccess():
    htaccess = SITE_TMP / ".htaccess"
    htaccess.write_text(
        """Header set Cache-Control "public, max-age=60"
Header set X-Dir-Config "active"
Header set X-Frame-Options "SAMEORIGIN"
""",
        encoding="utf-8",
    )


def write_nginx_conf(path: Path, port: int, pidfile: Path):
    conf = f"""worker_processes 4;
pid {pidfile};
error_log {TMP_DIR}/nginx_error.log warn;

events {{
    worker_connections 2048;
    use kqueue;
    multi_accept on;
}}

http {{
    default_type application/octet-stream;
    types {{
        text/html html htm;
        text/css css;
        application/javascript js;
        application/json json;
        text/plain txt;
    }}

    access_log off;
    sendfile on;
    tcp_nopush on;
    tcp_nodelay on;
    keepalive_timeout 65;
    keepalive_requests 10000;

    open_file_cache max=1000 inactive=20s;
    open_file_cache_valid 30s;
    open_file_cache_min_uses 1;
    open_file_cache_errors on;

    client_body_temp_path {TMP_DIR}/nginx_body;
    proxy_temp_path {TMP_DIR}/nginx_proxy;
    fastcgi_temp_path {TMP_DIR}/nginx_fastcgi;
    uwsgi_temp_path {TMP_DIR}/nginx_uwsgi;
    scgi_temp_path {TMP_DIR}/nginx_scgi;

    server {{
        listen 127.0.0.1:{port} backlog=4096;
        server_name localhost;
        root {SITE_TMP};
        index index.html;

        location / {{
            try_files $uri $uri/ =404;
        }}
    }}
}}
"""
    path.write_text(conf, encoding="utf-8")


def get_process_tree_stats(root_pid: int):
    """Return (total_rss_kb, total_cpu_pct, proc_count, pids) for root_pid and all descendants."""
    try:
        out = subprocess.check_output(
            ["ps", "-eo", "pid=,ppid=,rss=,%cpu="], text=True, stderr=subprocess.DEVNULL
        )
    except Exception:
        return 0.0, 0.0, 0, []

    children_map = {}
    info = {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) < 4:
            continue
        try:
            pid = int(parts[0])
            ppid = int(parts[1])
            rss_kb = float(parts[2])
            cpu = float(parts[3])
        except ValueError:
            continue
        children_map.setdefault(ppid, []).append(pid)
        info[pid] = (rss_kb, cpu)

    if root_pid not in info:
        return 0.0, 0.0, 0, []

    visited = []
    stack = [root_pid]
    while stack:
        p = stack.pop()
        if p in info and p not in visited:
            visited.append(p)
            stack.extend(children_map.get(p, []))

    total_rss_kb = sum(info[p][0] for p in visited)
    total_cpu = sum(info[p][1] for p in visited)
    return total_rss_kb, total_cpu, len(visited), visited


def wait_for_http(port: int, timeout: float = 8.0):
    deadline = time.time() + timeout
    url = f"http://127.0.0.1:{port}/"
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=1.0) as resp:
                body = resp.read().decode("utf-8", errors="ignore")
                if resp.status == 200 and "Hello, World!" in body:
                    return True
        except Exception:
            time.sleep(0.15)
    return False


def stop_process_tree(root_pid: int, proc: subprocess.Popen = None):
    _, _, _, pids = get_process_tree_stats(root_pid)
    for pid in reversed(pids):
        try:
            os.kill(pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    if proc is not None:
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
    time.sleep(0.3)
    _, _, _, remaining = get_process_tree_stats(root_pid)
    for pid in reversed(remaining):
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def run_single_scenario(port: int, root_pid: int, scenario: dict):
    samples_rss_mb = []
    samples_cpu = []
    stop_event = threading.Event()

    def sampler():
        # Skip initial warmup period so CPU% reflects steady-state load
        time.sleep(scenario["warmup"] + 0.5)
        while not stop_event.is_set():
            rss_kb, cpu_pct, _, _ = get_process_tree_stats(root_pid)
            if rss_kb > 0:
                samples_rss_mb.append(rss_kb / 1024.0)
                samples_cpu.append(cpu_pct)
            time.sleep(0.2)

    t = threading.Thread(target=sampler, daemon=True)
    t.start()

    cmd = [
        str(BENCH_BIN),
        "--addr", f"127.0.0.1:{port}",
        "--path", "/",
        "-c", str(scenario["connections"]),
        "-d", str(scenario["duration"]),
        "-w", str(scenario["warmup"]),
        "-t", "6",
    ]
    if scenario["close"]:
        cmd.append("--close")

    out = subprocess.check_output(cmd, text=True)
    stop_event.set()
    t.join(timeout=2)

    bench_data = json.loads(out.strip().splitlines()[-1])
    avg_rss = sum(samples_rss_mb) / len(samples_rss_mb) if samples_rss_mb else 0.0
    peak_rss = max(samples_rss_mb) if samples_rss_mb else 0.0
    avg_cpu = sum(samples_cpu) / len(samples_cpu) if samples_cpu else 0.0
    peak_cpu = max(samples_cpu) if samples_cpu else 0.0
    rps_per_core = bench_data["rps"] / (avg_cpu / 100.0) if avg_cpu > 1.0 else 0.0

    bench_data.update({
        "rss_avg_mb": round(avg_rss, 2),
        "rss_peak_mb": round(peak_rss, 2),
        "cpu_avg_pct": round(avg_cpu, 1),
        "cpu_peak_pct": round(peak_cpu, 1),
        "rps_per_core": round(rps_per_core, 1),
    })
    return bench_data


def benchmark_server(name: str, key: str, port: int, start_fn, scenarios: list):
    print(f"\n>>> Starting {name} on port {port} ...", flush=True)
    proc, root_pid = start_fn()
    try:
        if not wait_for_http(port):
            raise RuntimeError(f"{name} failed to start on port {port}")
        time.sleep(0.5)
        idle_rss_kb, idle_cpu, proc_count, _ = get_process_tree_stats(root_pid)
        idle_rss_mb = round(idle_rss_kb / 1024.0, 2)
        print(f"    Ready (PID={root_pid}, procs={proc_count}, idle RSS={idle_rss_mb:.2f} MB)", flush=True)

        results = {
            "name": name,
            "key": key,
            "idle_rss_mb": idle_rss_mb,
            "process_count": proc_count,
            "scenarios": {},
        }

        for sc in scenarios:
            print(f"    Running {sc['name']} ...", flush=True)
            data = run_single_scenario(port, root_pid, sc)
            results["scenarios"][sc["id"]] = data
            print(
                f"      -> {data['rps']:,.0f} req/s | avg {data['avg_ms']:.2f}ms (p99 {data['p99_ms']:.2f}ms) | "
                f"RSS {data['rss_peak_mb']:.2f} MB | CPU {data['cpu_avg_pct']:.1f}% | err={data['errors']}",
                flush=True,
            )
            time.sleep(0.5)

        return results
    finally:
        stop_process_tree(root_pid, proc)


def main():
    setup_tmp_dir()
    nginx_bin = shutil.which("nginx")
    httpd_bin = shutil.which("httpd") or "/usr/sbin/httpd"

    all_results = {
        "system": {
            "ncpu": int(subprocess.check_output(["sysctl", "-n", "hw.ncpu"], text=True).strip()),
            "mem_gb": round(int(subprocess.check_output(["sysctl", "-n", "hw.memsize"], text=True).strip()) / (1024**3)),
            "arch": subprocess.check_output(["uname", "-m"], text=True).strip(),
            "site_bytes": (SITE_TMP / "index.html").stat().st_size,
        },
        "scenarios": SCENARIOS,
        "servers": [],
    }

    # 1. RustHTTPd (with .rws.toml enabled)
    def start_rust():
        p = subprocess.Popen(
            [
                str(RUST_BIN),
                "--config", str(ROOT_DIR / "server.toml"),
                "--listen", "127.0.0.1:18080",
                "--root", str(SITE_TMP),
                "--workers", "4",
                "--no-log",
            ],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        return p, p.pid

    all_results["servers"].append(
        benchmark_server("RustHTTPd (Rust / .rws.toml ON)", "rust_httpd", 18080, start_rust, SCENARIOS)
    )

    # 2. Nginx (if installed)
    if nginx_bin:
        nginx_conf = TMP_DIR / "nginx.conf"
        nginx_pid = TMP_DIR / "nginx.pid"
        write_nginx_conf(nginx_conf, 18081, nginx_pid)

        def start_nginx():
            p = subprocess.Popen(
                [nginx_bin, "-c", str(nginx_conf), "-g", "daemon off;"],
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
            )
            return p, p.pid

        all_results["servers"].append(
            benchmark_server("Nginx (4 workers, tuned)", "nginx", 18081, start_nginx, SCENARIOS)
        )
    else:
        print("\n[!] nginx binary not found, skipping Nginx.", flush=True)

    # 3. Apache 2.4 (mpm_event, AllowOverride None)
    apache_conf = TMP_DIR / "apache.conf"
    apache_pid = TMP_DIR / "apache.pid"
    write_apache_conf(apache_conf, 18082, apache_pid, allow_override=False)

    def start_apache():
        p = subprocess.Popen(
            [httpd_bin, "-f", str(apache_conf), "-DFOREGROUND"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        return p, p.pid

    all_results["servers"].append(
        benchmark_server("Apache 2.4 (mpm_event)", "apache_event", 18082, start_apache, SCENARIOS)
    )

    # 4. Apache 2.4 (mpm_event + .htaccess enabled) — for direct per-dir config comparison
    write_htaccess()
    apache_ht_conf = TMP_DIR / "apache_htaccess.conf"
    apache_ht_pid = TMP_DIR / "apache_htaccess.pid"
    write_apache_conf(apache_ht_conf, 18083, apache_ht_pid, allow_override=True)

    def start_apache_ht():
        p = subprocess.Popen(
            [httpd_bin, "-f", str(apache_ht_conf), "-DFOREGROUND"],
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        return p, p.pid

    all_results["servers"].append(
        benchmark_server(
            "Apache 2.4 (+ .htaccess ON)",
            "apache_htaccess",
            18083,
            start_apache_ht,
            SCENARIOS,
        )
    )

    out_path = ROOT_DIR / "bench/results.json"
    out_path.write_text(json.dumps(all_results, indent=2, ensure_ascii=False), encoding="utf-8")
    print(f"\nSaved full benchmark results to {out_path}")


if __name__ == "__main__":
    main()
