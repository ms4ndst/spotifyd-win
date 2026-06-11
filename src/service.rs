use color_eyre::eyre::{self, Context, eyre};
use log::{error, info};
use std::{
    ffi::OsString,
    sync::mpsc,
    time::Duration,
};
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

pub(crate) const SERVICE_NAME: &str = "spotifyd-win";
const SERVICE_DISPLAY: &str = "spotifyd-win — Spotify Connect daemon";
const SERVICE_DESCRIPTION: &str = "Headless Spotify Connect endpoint. Streams audio via the default Windows output device.";
const SERVICE_TYPE: ServiceType = ServiceType::OWN_PROCESS;

/// Install the current executable as a Windows Service.
pub(crate) fn install(auto_start: bool) -> eyre::Result<()> {
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    ).wrap_err("failed to open SCM (run as Administrator?)")?;

    let exe = std::env::current_exe().wrap_err("failed to resolve current_exe()")?;
    let info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(SERVICE_DISPLAY),
        service_type: SERVICE_TYPE,
        start_type: if auto_start { ServiceStartType::AutoStart } else { ServiceStartType::OnDemand },
        error_control: ServiceErrorControl::Normal,
        executable_path: exe,
        launch_arguments: vec![OsString::from("run-service")],
        dependencies: vec![],
        account_name: None,
        account_password: None,
    };

    let service = manager.create_service(
        &info,
        ServiceAccess::CHANGE_CONFIG | ServiceAccess::START,
    ).wrap_err("CreateService failed")?;

    service.set_description(SERVICE_DESCRIPTION).ok();
    info!("Installed Windows service '{SERVICE_NAME}'. Start it via `sc start {SERVICE_NAME}` or `services.msc`.");
    Ok(())
}

/// Remove the service registration.
pub(crate) fn uninstall() -> eyre::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)
        .wrap_err("failed to open SCM (run as Administrator?)")?;
    let service = manager.open_service(SERVICE_NAME, ServiceAccess::DELETE)
        .wrap_err("failed to open service for deletion")?;
    service.delete().wrap_err("DeleteService failed")?;
    info!("Uninstalled Windows service '{SERVICE_NAME}'.");
    Ok(())
}

// The SCM entry point. The `windows-service` macro generates `ffi_service_main`
// that delegates here with the args the SCM passed at start time.
define_windows_service!(ffi_service_main, service_main);

fn service_main(_args: Vec<OsString>) {
    if let Err(err) = run_service() {
        error!("service terminated abnormally: {err:?}");
    }
}

/// Hand control to the SCM dispatcher. Returns once the service has stopped.
pub(crate) fn run_as_service() -> eyre::Result<()> {
    service_dispatcher::start(SERVICE_NAME, ffi_service_main)
        .map_err(|e| eyre!("SCM dispatcher failed: {e}"))
}

fn run_service() -> eyre::Result<()> {
    let (shutdown_tx, shutdown_rx) = mpsc::channel::<()>();

    let event_handler = move |control_event| -> ServiceControlHandlerResult {
        match control_event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = shutdown_tx.send(());
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    };

    let status_handle = service_control_handler::register(SERVICE_NAME, event_handler)
        .wrap_err("register_service_control_handler failed")?;

    status_handle.set_service_status(ServiceStatus {
        service_type: SERVICE_TYPE,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    })?;

    // The daemon is run by main.rs::run_daemon — but in service mode it needs a
    // future-based shutdown signal driven by the SCM channel above. We bridge the
    // mpsc::Receiver into an async oneshot inside the main entry point.
    let result = crate::run_service_inner(shutdown_rx);

    status_handle.set_service_status(ServiceStatus {
        service_type: SERVICE_TYPE,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(if result.is_ok() { 0 } else { 1 }),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    })?;

    result
}
