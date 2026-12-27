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
    /// Print every sensor with its current value and exit (run as administrator for PawnIO sensors)
    #[arg(long, conflicts_with_all = ["console", "install_service", "uninstall_service"])]
    dump: bool,
}

fn main() -> ExitCode {
    // LocalSystem process: dependent and later DLL loads only from System32, never PATH or the working directory.
    unsafe { windows_sys::Win32::System::LibraryLoader::SetDefaultDllDirectories(windows_sys::Win32::System::LibraryLoader::LOAD_LIBRARY_SEARCH_SYSTEM32) };
    // Never follow junctions planted by standard users (EnforceRedirectionTrust). Not supported before Windows 10 22H2: ignored.
    let enforce = 1u32;
    unsafe {
        use windows_sys::Win32::System::Threading::{ProcessRedirectionTrustPolicy, SetProcessMitigationPolicy};
        SetProcessMitigationPolicy(ProcessRedirectionTrustPolicy, (&raw const enforce).cast(), size_of::<u32>());
    }
    let args = Args::parse();
    if args.dump {
        return dump();
    }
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

fn dump() -> ExitCode {
    let mut reg = Registry::probe_all(providers::all(settings::load().pawnio_enabled));
    let ids = reg.descriptors().iter().map(|d| d.id.clone()).collect();
    reg.poll(&ids);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let v = reg.poll(&ids);
    println!("{:?}", providers::kernel_status());
    for line in providers::report::lines(settings::load().pawnio_enabled) {
        println!("{line}");
    }
    for d in reg.devices() {
        println!("Port {}: {}", d.id, d.port);
    }
    for d in reg.descriptors() {
        let val = v.get(&d.id).map_or_else(|| "-".into(), |x| format!("{x:.3} {:?}", d.unit));
        println!("{:<26} {:<34} {:<30} {val}", d.id, d.device, d.name);
    }
    ExitCode::SUCCESS
}

fn run(args: &Args, shutdown: impl Future<Output = ()>) -> anyhow::Result<()> {
    let config = settings::load();
    info!(?config, "settings");
    let (desc_tx, desc_rx) = mpsc::channel();
    let (hub_tx, hub_rx) = mpsc::channel::<Arc<Hub>>();
    // Closed when the poller thread ends, even by a panic: without it the service would run on without readings.
    let (alive, poller_gone) = tokio::sync::oneshot::channel::<()>();
    // Providers hold thread-affine OS handles: they live and die on this thread.
    let poller = std::thread::Builder::new().name("hw-poller".into()).spawn(move || {
        let _alive = alive;
        let registry = Registry::probe_all(providers::all(config.pawnio_enabled));
        if !config.pawnio_enabled {
            providers::pawnio_disabled();
        }
        let report = providers::report::lines(config.pawnio_enabled);
        if desc_tx.send((registry.descriptors().to_vec(), registry.devices(), report)).is_ok() {
            if let Ok(hub) = hub_rx.recv() {
                subscription::run_poller(&hub, registry);
            }
        }
    })?;
    let (descriptors, devices, report) = desc_rx.recv().context("hardware probe thread terminated")?;
    info!(sensors = descriptors.len(), "hardware probe complete");
    let kernel = providers::kernel_status();
    info!(?kernel, "kernel status");
    let hub = Arc::new(Hub::new(descriptors, kernel, config));
    hub.set_probe_info(devices, report);
    hub_tx.send(hub.clone()).ok();

    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, args.port));
    let res = rt.block_on(async {
        tokio::select! {
            r = server::serve(addr, hub.clone()) => r.with_context(|| format!("WebSocket server on {addr}")),
            () = shutdown => Ok(()),
            _ = poller_gone => Err(anyhow::anyhow!("hardware polling thread terminated")),
        }
    });
    hub.shutdown();
    let _ = poller.join();
    res
}
