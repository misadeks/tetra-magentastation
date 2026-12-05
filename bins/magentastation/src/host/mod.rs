mod api;
mod discovery;
pub mod engine;
mod history;
mod ipc;
mod logging;
mod metrics;
mod server;
mod service;
mod supervisor;

pub fn run(path: &std::path::Path) -> Result<(), String> {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let config = tetra_station::bootstrap::HostConfig::load(path).map_err(|error| format!("invalid host configuration: {error}"))?;
    let _log_guard = logging::initialize(&config.logging, "host.log")?;
    let running = Arc::new(AtomicBool::new(true));
    let signal = running.clone();
    ctrlc::set_handler(move || {
        signal.store(false, Ordering::Release);
    })
    .map_err(|e| e.to_string())?;
    let lifetime = uuid::Uuid::new_v4().to_string();
    let (supervisor, notices, voices, supervisor_thread) = supervisor::Supervisor::spawn(
        lifetime.clone(),
        running.clone(),
        config.supervisor.max_fault_restarts,
        config.supervisor.restart_delay_ms,
        config.supervisor.init_timeout_ms,
        config.logging.clone(),
    );
    let (requests, request_rx) = crossbeam_channel::bounded(32);
    let mut service = service::Service::new(lifetime, supervisor, requests, &config.storage.database);
    service.configure_bootstrap(&config);
    let server = server::Server::bind(&config, service.clone(), running.clone())?;
    let monitor_service = service.clone();
    let monitor_running = running.clone();
    let database = config.storage.database.clone();
    let monitor = std::thread::spawn(move || {
        while monitor_running.load(Ordering::Acquire) {
            let sample = metrics::Resources::collect(&database);
            *monitor_service.resources.lock().unwrap() = sample;
            monitor_service.broadcast("health", monitor_service.health());
            for _ in 0..100 {
                if !monitor_running.load(Ordering::Acquire) {
                    break;
                }

                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    });
    let worker = api::Worker::spawn(config, service.clone(), request_rx, notices, running.clone());
    let voice_running = running.clone();
    let voice_thread = std::thread::spawn(move || {
        while voice_running.load(Ordering::Acquire) {
            if let Ok(voice) = voices.recv_timeout(std::time::Duration::from_millis(10)) {
                service.downlink(voice);
            }
        }
    });
    let result = server.run();
    running.store(false, Ordering::Release);
    supervisor_thread.join().map_err(|_| "radio supervisor panicked")?;
    worker.join().map_err(|_| "station store worker panicked")?;
    voice_thread.join().map_err(|_| "speech router panicked")?;
    monitor.join().map_err(|_| "host resource monitor panicked")?;
    result
}

pub fn initialize_radio_key_store(path: &std::path::Path) -> Result<(), String> {
    use std::{
        net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
        time::Duration,
    };
    let config = tetra_station::bootstrap::HostConfig::load(path).map_err(|error| error.to_string())?;
    let bind = match config.management.bind {
        IpAddr::V4(address) if address.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(address) if address.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        address => address,
    };
    if TcpStream::connect_timeout(&SocketAddr::new(bind, config.management.port), Duration::from_millis(250)).is_ok() {
        return Err("stop the host before initializing private radio-key storage".into());
    }
    let authentication = config
        .radio_authentication
        .as_ref()
        .ok_or("host radio-key storage is not configured")?;
    let store = tetra_station::Store::open(&config.storage.database, &config.storage.binding).map_err(|error| error.to_string())?;
    let document = store
        .read_revision(&store.heads().map_err(|error| error.to_string())?.boot_selected)
        .map_err(|error| error.to_string())?;
    let home = document
        .codeplug
        .networks
        .iter()
        .find(|network| network.id == document.codeplug.home_network)
        .ok_or("home network missing")?;
    if document.subscriber.issi != authentication.issi || home.mcc != authentication.mcc || home.mnc != authentication.mnc {
        return Err("radio-key storage is bound to a different ITSI".into());
    }
    if let Some(parent) = authentication.key_file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let metadata = tetra_station::radio_key::initialize_disabled(&authentication.key_file).map_err(|error| error.to_string())?;
    println!("{}", serde_json::to_string(&metadata).map_err(|error| error.to_string())?);
    Ok(())
}

pub fn migrate_store(path: &std::path::Path) -> Result<(), String> {
    use std::{
        fs::OpenOptions,
        net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
        time::Duration,
    };
    let config = tetra_station::bootstrap::HostConfig::load(path).map_err(|error| error.to_string())?;
    let bind = match config.management.bind {
        IpAddr::V4(address) if address.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(address) if address.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        address => address,
    };
    if TcpStream::connect_timeout(&SocketAddr::new(bind, config.management.port), Duration::from_millis(250)).is_ok() {
        return Err("configured management listener is live; stop the host before offline store migration".into());
    }
    let default_target = tetra_station::TargetProfile::default();
    let migration = tetra_station::Store::migrate_v1(
        &config.storage.database,
        &config.storage.binding,
        config.radio_limits.as_ref().unwrap_or(&default_target),
    )
    .map_err(|error| error.to_string())?;
    let mut receipt_name = migration.backup.as_os_str().to_os_string();
    receipt_name.push(".receipt.json");
    let receipt_path = std::path::PathBuf::from(receipt_name);
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut receipt = options.open(&receipt_path)?;
        serde_json::to_writer_pretty(
            &mut receipt,
            &serde_json::json!({
                "schema_version":tetra_station::store::SCHEMA_VERSION,"backup":migration.backup,
                "legacy_devices":migration.legacy_devices,"warnings":migration.warnings
            }),
        )?;
        receipt.sync_all()?;
        Ok::<_, Box<dyn std::error::Error>>(())
    })();
    if let Err(error) = result {
        return Err(format!(
            "store migrated, but protected receipt could not be completed: {error}; recover legacy hardware from backup {}",
            migration.backup.display()
        ));
    }
    eprintln!(
        "Store migrated. Backup: {}. Migration receipt: {}.",
        migration.backup.display(),
        receipt_path.display()
    );
    Ok(())
}
