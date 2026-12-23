use crate::Args;
use anyhow::Context;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::Notify;
use tracing::{error, info, Level};
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
    ServiceFailureActions, ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult, ServiceStatusHandle};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
use windows_service::{define_windows_service, service_dispatcher};
use windows_sys::Win32::Foundation::{ERROR_FAILED_SERVICE_CONTROLLER_CONNECT, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_EXISTS};

pub const NAME: &str = "HWAX";
const DISPLAY: &str = "HWAX Hardware Monitor";
const DESCRIPTION: &str = "HWAX hardware sensor daemon: serves CPU/GPU/RAM/storage/network sensors on ws://127.0.0.1 to the HWAX UI and Stream Deck plugin.";
const LOG_MAX: u64 = 1 << 20;
static ARGS: OnceLock<Args> = OnceLock::new();

fn os_err(e: &windows_service::Error) -> Option<u32> {
    match e {
        windows_service::Error::Winapi(io) => io.raw_os_error().map(|c| c as u32),
        _ => None,
    }
}

/// Runs under the Service Control Manager. Returns Ok(false) if not started by the SCM.
pub fn dispatch(args: Args) -> anyhow::Result<bool> {
    ARGS.set(args).ok();
    match service_dispatcher::start(NAME, ffi_service_main) {
        Ok(()) => Ok(true),
        Err(e) if os_err(&e) == Some(ERROR_FAILED_SERVICE_CONTROLLER_CONNECT) => Ok(false),
        Err(e) => Err(e).context("service dispatcher"),
    }
}

define_windows_service!(ffi_service_main, service_main);

/// `service-logs` next to this exe, i.e. right under the admin-only `Program Files\HWAX` (see installer\hwax.iss) and
/// not in the UI's user-writable `logs`. "Export log" in the UI reads it.
fn log_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("service-logs")))
        .unwrap_or_else(crate::settings::data_dir)
}

/// Falls back to the data dir, if that one could be locked down; never logs to an unprotected folder.
fn open_log(data_ok: bool) -> (Option<File>, Option<std::io::Error>) {
    let data = crate::settings::data_dir();
    let (dir, err) = match crate::settings::harden_dir(&log_dir()) {
        Ok(()) => {
            if data_ok {
                for f in ["hwax-daemon.log", "hwax-daemon.log.old"] {
                    let _ = fs::remove_file(data.join(f));
                }
            }
            (log_dir(), None)
        }
        Err(e) if data_ok => (data, Some(e)),
        Err(e) => return (None, Some(e)),
    };
    let path = dir.join("hwax-daemon.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = fs::rename(&path, path.with_extension("log.old"));
    }
    (OpenOptions::new().create(true).append(true).open(path).ok(), err)
}

fn set_state(h: &ServiceStatusHandle, state: ServiceState, exit: u32) {
    let _ = h.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running { ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN } else { ServiceControlAccept::empty() },
        exit_code: if exit == 0 { ServiceExitCode::Win32(0) } else { ServiceExitCode::ServiceSpecific(exit) },
        checkpoint: 0,
        wait_hint: if state == ServiceState::StopPending { Duration::from_secs(5) } else { Duration::default() },
        process_id: None,
    });
}

fn service_main(_: Vec<OsString>) {
    let Some(args) = ARGS.get() else { return };
    let hardened = crate::settings::harden_data_dir();
    if hardened.is_err() {
        crate::settings::disable_save();
    }
    let (log, log_err) = open_log(hardened.is_ok());
    if let Some(f) = log {
        tracing_subscriber::fmt()
            .with_max_level(if args.verbose { Level::DEBUG } else { Level::INFO })
            .with_target(false)
            .with_ansi(false)
            .with_writer(Mutex::new(f))
            .init();
    }
    if let Err(e) = hardened {
        error!(error = %e, "data directory not protected: settings changes will not be saved");
    }
    if let Some(e) = log_err {
        error!(error = %e, "install-dir log folder not usable, logging to the data directory");
    }
    let stop = Arc::new(Notify::new());
    let stop_h = stop.clone();
    let handler = move |c| match c {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            stop_h.notify_one();
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let h = match service_control_handler::register(NAME, handler) {
        Ok(h) => h,
        Err(e) => return error!("service handler registration failed: {e}"),
    };
    set_state(&h, ServiceState::Running, 0);
    info!(version = env!("CARGO_PKG_VERSION"), "service started");
    let stopping = h;
    let res = crate::run(args, async move {
        stop.notified().await;
        info!("service stop requested");
        set_state(&stopping, ServiceState::StopPending, 0);
    });
    if let Err(e) = &res {
        error!("{e:#}");
    }
    set_state(&h, ServiceState::Stopped, u32::from(res.is_err()));
}

pub fn install(port: u16) -> anyhow::Result<()> {
    let mgr = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)
        .context("open Service Control Manager (run as administrator)")?;
    let info = ServiceInfo {
        name: NAME.into(),
        display_name: DISPLAY.into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: std::env::current_exe()?,
        launch_arguments: if port == hwax_protocol::DEFAULT_PORT { vec![] } else { vec!["--port".into(), port.to_string().into()] },
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };
    let access = ServiceAccess::CHANGE_CONFIG | ServiceAccess::START | ServiceAccess::QUERY_STATUS;
    let svc = match mgr.create_service(&info, access) {
        Ok(s) => s,
        Err(e) if os_err(&e) == Some(ERROR_SERVICE_EXISTS) => {
            let s = mgr.open_service(NAME, access)?;
            s.change_config(&info)?;
            s
        }
        Err(e) => return Err(e).context("create service"),
    };
    svc.set_description(DESCRIPTION)?;
    let restart = |secs| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(secs) };
    svc.update_failure_actions(ServiceFailureActions {
        reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(86400)),
        reboot_msg: None,
        command: None,
        actions: Some(vec![restart(5), restart(30), ServiceAction { action_type: ServiceActionType::None, delay: Duration::default() }]),
    })?;
    svc.set_failure_actions_on_non_crash_failures(true)?;
    if svc.query_status()?.current_state == ServiceState::Stopped {
        svc.start::<&str>(&[]).context("start service")?;
    }
    println!("Service '{NAME}' installed and started.");
    Ok(())
}

pub fn uninstall() -> anyhow::Result<()> {
    let mgr = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).context("open Service Control Manager")?;
    let svc = match mgr.open_service(NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE) {
        Ok(s) => s,
        Err(e) if os_err(&e) == Some(ERROR_SERVICE_DOES_NOT_EXIST) => {
            println!("Service '{NAME}' is not installed.");
            return Ok(());
        }
        Err(e) => return Err(e).context("open service (run as administrator)"),
    };
    if svc.query_status()?.current_state != ServiceState::Stopped {
        let _ = svc.stop();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(15) && svc.query_status()?.current_state != ServiceState::Stopped {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    svc.delete().context("delete service")?;
    println!("Service '{NAME}' removed.");
    Ok(())
}
