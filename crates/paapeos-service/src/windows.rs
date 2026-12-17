//! Windows: the service control manager (register, start, stop, delete) and
//! the side of a program that runs as a service.
//!
//! The crate forbids `unsafe` code. The usual way to write a service with
//! `windows-service` is its `define_windows_service!` macro, whose entry
//! point reads the service's arguments through a raw pointer, in an
//! `unsafe` block. This module does not use it: its entry point is a plain
//! `extern "system" fn` that ignores those arguments (the program reads its
//! own command line, which the service was registered with), so nothing
//! here is `unsafe`.

use std::ffi::OsString;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceControl, ServiceControlAccept,
    ServiceErrorControl, ServiceExitCode, ServiceFailureActions, ServiceFailureResetPeriod,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_dispatcher;
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

fn said(error: &windows_service::Error) -> String {
    match error {
        windows_service::Error::Winapi(inner) => inner.to_string(),
        other => other.to_string(),
    }
}

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager, String> {
    ServiceManager::local_computer(None::<&str>, access)
        .map_err(|error| format!("cannot open the service control manager: {}", said(&error)))
}

/// Whether this process may register services: an administrator's.
#[must_use]
pub fn can_create_services() -> bool {
    manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE).is_ok()
}

/// `None` when the service is not registered; else whether it runs.
#[must_use]
pub fn service_state(name: &str) -> Option<bool> {
    let manager = manager(ServiceManagerAccess::CONNECT).ok()?;
    let service = manager
        .open_service(name, ServiceAccess::QUERY_STATUS)
        .ok()?;
    let status = service.query_status().ok()?;
    Some(status.current_state != ServiceState::Stopped)
}

/// Registers the service (or updates it), started at boot as `account`
/// with no password (a virtual account), restarted when it crashes.
///
/// # Errors
///
/// What the service control manager said.
pub fn register(
    name: &str,
    display: &str,
    binary: &Path,
    args: &[String],
    account: &str,
    exists: bool,
) -> Result<(), String> {
    let manager = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    let info = ServiceInfo {
        name: name.into(),
        display_name: display.into(),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: binary.to_path_buf(),
        launch_arguments: args.iter().map(OsString::from).collect(),
        dependencies: Vec::new(),
        account_name: Some(account.into()),
        account_password: None,
    };
    // START: Windows asks for it to set an action that restarts the service.
    // DELETE: to take back a new registration that could not be finished.
    let access = ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::DELETE;
    let service = if exists {
        let service = manager
            .open_service(name, access)
            .map_err(|error| format!("cannot open the service {name}: {}", said(&error)))?;
        service
            .change_config(&info)
            .map_err(|error| format!("cannot update the service {name}: {}", said(&error)))?;
        service
    } else {
        manager
            .create_service(&info, access)
            .map_err(|error| format!("cannot register the service {name}: {}", said(&error)))?
    };
    let described = describe(&service, name, display);
    if described.is_err() && !exists {
        let _ = service.delete();
    }
    described
}

/// The service's description, and that a crash restarts it.
fn describe(
    service: &windows_service::service::Service,
    name: &str,
    display: &str,
) -> Result<(), String> {
    service
        .set_description(display)
        .map_err(|error| format!("cannot describe the service {name}: {}", said(&error)))?;
    // A crash restarts it after five seconds; an exit with a code (3: the
    // server refused the machine) does not.
    let restart = ServiceAction {
        action_type: ServiceActionType::Restart,
        delay: Duration::from_secs(5),
    };
    service
        .update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 3600)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![restart.clone(), restart.clone(), restart]),
        })
        .map_err(|error| format!("cannot set what restarts {name}: {}", said(&error)))
}

fn wait_for(
    service: &windows_service::service::Service,
    state: ServiceState,
    timeout: Duration,
) -> Result<ServiceState, String> {
    let started = Instant::now();
    loop {
        let now = service
            .query_status()
            .map_err(|error| said(&error))?
            .current_state;
        if now == state || started.elapsed() > timeout {
            return Ok(now);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// Starts the service and waits until it runs.
///
/// # Errors
///
/// It did not start, or stopped at once.
pub fn start(name: &str) -> Result<(), String> {
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let service = manager
        .open_service(name, ServiceAccess::START | ServiceAccess::QUERY_STATUS)
        .map_err(|error| format!("cannot open the service {name}: {}", said(&error)))?;
    service
        .start::<&str>(&[])
        .map_err(|error| format!("cannot start the service {name}: {}", said(&error)))?;
    match wait_for(&service, ServiceState::Running, Duration::from_secs(30))? {
        ServiceState::Running => Ok(()),
        other => Err(format!(
            "the service {name} did not start (it is {other:?})"
        )),
    }
}

/// Asks the service to stop and waits for it, up to `timeout` and a little
/// more. A service that does not run is fine.
///
/// # Errors
///
/// It could not be asked, or did not stop in time.
pub fn stop(name: &str, timeout: Duration) -> Result<(), String> {
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let service = manager
        .open_service(name, ServiceAccess::STOP | ServiceAccess::QUERY_STATUS)
        .map_err(|error| format!("cannot open the service {name}: {}", said(&error)))?;
    let status = service.query_status().map_err(|error| said(&error))?;
    if status.current_state == ServiceState::Stopped {
        return Ok(());
    }
    if status.current_state != ServiceState::StopPending {
        service
            .stop()
            .map_err(|error| format!("cannot stop the service {name}: {}", said(&error)))?;
    }
    match wait_for(
        &service,
        ServiceState::Stopped,
        timeout + Duration::from_secs(10),
    )? {
        ServiceState::Stopped => Ok(()),
        other => Err(format!("the service {name} did not stop (it is {other:?})")),
    }
}

/// Removes the service (Windows deletes it once nothing holds it open).
///
/// # Errors
///
/// What the service control manager said.
pub fn delete(name: &str) -> Result<(), String> {
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let result = manager
        .open_service(name, ServiceAccess::DELETE)
        .and_then(|service| service.delete());
    match result {
        Ok(()) => Ok(()),
        // Already gone, or already marked for deletion.
        Err(windows_service::Error::Winapi(error))
            if matches!(error.raw_os_error(), Some(1060 | 1072)) =>
        {
            Ok(())
        }
        Err(error) => Err(format!(
            "cannot remove the service {name}: {}",
            said(&error)
        )),
    }
}

/// What runs as the service: it gets a receiver that yields once when the
/// service control manager asks it to stop, and returns its exit code.
pub type Body = fn(Receiver<()>) -> i32;

struct Running {
    name: &'static str,
    body: Body,
    stop_hint: Duration,
}

static RUNNING: OnceLock<Running> = OnceLock::new();

/// Runs `body` as the Windows service `name`: hands control to the service
/// control manager, which calls back on another thread, and returns when
/// the service stopped. `stop_hint` is how long stopping may take (the
/// grace period of what runs, and a margin).
///
/// # Errors
///
/// When the program was not started by the service control manager.
pub fn run(name: &'static str, stop_hint: Duration, body: Body) -> Result<(), String> {
    RUNNING
        .set(Running {
            name,
            body,
            stop_hint,
        })
        .map_err(|_| "the service is already running".to_string())?;
    service_dispatcher::start(name, service_main).map_err(|error| {
        format!(
            "not started as a Windows service ({}); this command is for the service control \
             manager",
            said(&error)
        )
    })
}

fn status(state: ServiceState, exit_code: ServiceExitCode, wait_hint: Duration) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: if state == ServiceState::Running {
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN
        } else {
            ServiceControlAccept::empty()
        },
        exit_code,
        checkpoint: 0,
        wait_hint,
        process_id: None,
    }
}

/// The entry point the service control manager calls. Its arguments (a
/// count and a raw pointer) are not read, which keeps this safe.
extern "system" fn service_main(_count: u32, _arguments: *mut *mut u16) {
    let Some(running) = RUNNING.get() else {
        return;
    };
    let (stop, stopped) = channel::<()>();
    let stop: Mutex<Option<Sender<()>>> = Mutex::new(Some(stop));
    let handle: std::sync::Arc<OnceLock<service_control_handler::ServiceStatusHandle>> =
        std::sync::Arc::default();
    let for_handler = handle.clone();
    let hint = running.stop_hint;
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            if let Some(handle) = for_handler.get() {
                let _ = handle.set_service_status(status(
                    ServiceState::StopPending,
                    ServiceExitCode::NO_ERROR,
                    hint,
                ));
            }
            if let Some(stop) = stop.lock().ok().and_then(|mut stop| stop.take()) {
                let _ = stop.send(());
            }
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(registered) = service_control_handler::register(running.name, handler) else {
        return;
    };
    let _ = handle.set(registered);
    let _ = registered.set_service_status(status(
        ServiceState::Running,
        ServiceExitCode::NO_ERROR,
        Duration::ZERO,
    ));
    let code = (running.body)(stopped);
    let exit = match u32::try_from(code) {
        Ok(0) => ServiceExitCode::NO_ERROR,
        Ok(code) => ServiceExitCode::ServiceSpecific(code),
        Err(_) => ServiceExitCode::ServiceSpecific(1),
    };
    let _ = registered.set_service_status(status(ServiceState::Stopped, exit, Duration::ZERO));
}
