mod provider;
mod providers;
mod server;
mod service;
mod settings;
mod subscription;

use anyhow::Context;
use clap::Parser;
use hwax_protocol::DEFAULT_PORT;
use provider::Registry;
use std::net::{Ipv4Addr, SocketAddr};
use std::future::Future;
use std::process::ExitCode;
use std::sync::{mpsc, Arc};
use subscription::Hub;
use tracing::{error, info, Level};

#[derive(Parser, Clone)]
#[command(version, about = "HWAX hardware monitor daemon")]
struct Args {
    /// Run in foreground with logging to stdout (instead of as a Windows Service)
    #[arg(long, alias = "dev")]
    console: bool,
    /// WebSocket port (always bound to 127.0.0.1)
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,
    /// Debug-level logging
    #[arg(short, long)]
    verbose: bool,
    /// Register (or update) and start the Windows Service (administrator)
    #[arg(long, conflicts_with_all = ["console", "uninstall_service"])]
    install_service: bool,
    /// Stop and remove the Windows Service (administrator)
    #[arg(long, conflicts_with = "console")]
    uninstall_service: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    if args.install_service || args.uninstall_service {
        let r = if args.install_service { service::install(args.port) } else { service::uninstall() };
        return r.map_or_else(|e| { eprintln!("{e:#}"); ExitCode::FAILURE }, |()| ExitCode::SUCCESS);
    }
    if !args.console {
        return match service::dispatch(args) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => {
                eprintln!("Not started by the Service Control Manager. Use --console to run in foreground, or --install-service.");
                ExitCode::from(2)
            }
            Err(e) => { eprintln!("{e:#}"); ExitCode::FAILURE }
        };
    }
    tracing_subscriber::fmt()
        .with_max_level(if args.verbose { Level::DEBUG } else { Level::INFO })
        .with_target(false)
        .init();
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
        info!("Ctrl+C received, shutting down");
    };
    match run(&args, ctrl_c) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args, shutdown: impl Future<Output = ()>) -> anyhow::Result<()> {
    let config = settings::load();
    info!(?config, "settings");
    let (desc_tx, desc_rx) = mpsc::channel();
    let (hub_tx, hub_rx) = mpsc::channel::<Arc<Hub>>();
    // Providers hold thread-affine OS handles: they live and die on this thread.
    let poller = std::thread::Builder::new().name("hw-poller".into()).spawn(move || {
        let registry = Registry::probe_all(providers::all(config.pawnio_enabled));
        if !config.pawnio_enabled {
            providers::pawnio_disabled();
        }
        if desc_tx.send(registry.descriptors().to_vec()).is_ok() {
            if let Ok(hub) = hub_rx.recv() {
                subscription::run_poller(&hub, registry);
            }
        }
    })?;
    let descriptors = desc_rx.recv().context("hardware probe thread terminated")?;
    info!(sensors = descriptors.len(), "hardware probe complete");
    let kernel = providers::kernel_status();
    info!(?kernel, "kernel status");
    let hub = Arc::new(Hub::new(descriptors, kernel, config));
    hub_tx.send(hub.clone()).ok();

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, args.port));
    let res = rt.block_on(async {
        tokio::select! {
            r = server::serve(addr, hub.clone()) => r.with_context(|| format!("WebSocket server on {addr}")),
            () = shutdown => Ok(()),
        }
    });
    hub.shutdown();
    let _ = poller.join();
    res
}
