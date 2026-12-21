mod cache;
mod config;
mod http;
mod middleware;
mod server;

use clap::Parser;
use config::ServerConfig;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Parser)]
#[command(
    name = "rust_webserver",
    about = "Hybrid Rust web server: Nginx async performance + Apache per-directory flexibility"
)]
struct Cli {
    /// Path to server.toml configuration file
    #[arg(short, long, default_value = "server.toml")]
    config: PathBuf,

    /// Override listen address (e.g. 127.0.0.1:8080)
    #[arg(short, long)]
    listen: Option<String>,

    /// Override document root directory
    #[arg(short, long)]
    root: Option<PathBuf>,

    /// Override worker threads
    #[arg(short, long)]
    workers: Option<usize>,

    /// Disable access logging (recommended for benchmarking)
    #[arg(long)]
    no_log: bool,

    /// Disable .rws.toml per-directory config lookup
    #[arg(long)]
    no_dir_config: bool,
}

fn main() {
    let cli = Cli::parse();

    let mut cfg = if cli.config.exists() {
        match ServerConfig::load(&cli.config) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("Error: {}", e);
                std::process::exit(1);
            }
        }
    } else {
        ServerConfig::default()
    };

    if let Some(listen) = cli.listen {
        cfg.listen = listen;
    }
    if let Some(root) = cli.root {
        cfg.root = root;
    }
    if let Some(workers) = cli.workers {
        cfg.workers = workers;
    }
    if cli.no_log {
        cfg.access_log = false;
    }
    if cli.no_dir_config {
        cfg.allow_dir_config = false;
    }

    let workers = cfg.workers.max(1);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(workers)
        .enable_all()
        .build()
        .expect("Failed to build Tokio runtime");

    if let Err(e) = runtime.block_on(server::run_server(Arc::new(cfg))) {
        eprintln!("Server error: {}", e);
        std::process::exit(1);
    }
}
