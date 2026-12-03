mod api;
pub mod engine;
mod history;
mod ipc;
mod server;
mod service;
mod supervisor;

pub fn run(path: &std::path::Path) -> Result<(), String> {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    let config = tetra_station::bootstrap::HostConfig::load(path).map_err(|e| format!("invalid host configuration: {e}"))?;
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
    );
    let (requests, request_rx) = crossbeam_channel::bounded(32);
    let service = service::Service::new(lifetime, supervisor, requests);
    let server = server::Server::bind(&config, service.clone(), running.clone())?;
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
    result
}
