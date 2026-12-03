use super::*;
use std::thread;

fn fixture() -> (Service, thread::JoinHandle<()>) {
    let running = Arc::new(AtomicBool::new(false));
    let (supervisor, _, _, worker) = Supervisor::spawn("test-host".into(), running, 0, 1, 1, Default::default());
    let (requests, _) = bounded(1);
    let service = Service::new(
        "test-host".into(),
        supervisor,
        requests,
        &std::env::temp_dir().join("not-written.sqlite"),
    );
    (service, worker)
}

fn peer(service: &Service, session: &str) -> Receiver<Value> {
    let (tx, rx) = bounded(256);
    let (voice, _) = bounded(2);
    service
        .add(
            session.into(),
            Peer::new(HashSet::from([Role::Management]), tx, voice, Arc::new(AtomicBool::new(false))),
        )
        .unwrap();
    rx
}

#[test]
fn private_events_do_not_create_other_peers_sequence_gaps() {
    let (service, worker) = fixture();
    let a = peer(&service, "a");
    let b = peer(&service, "b");
    *service.storage.lock().unwrap() = json!({"state":"ready","marker":"before-bootstrap"});
    service.broadcast("configuration", json!({}));
    assert_eq!(service.bootstrap("a").unwrap()["sequence"], 0);
    let snapshot = service.bootstrap("b").unwrap();
    assert_eq!(snapshot["sequence"], 0);
    assert_eq!(snapshot["status"]["storage"]["marker"], "before-bootstrap");
    assert!(
        a.try_recv().is_err() && b.try_recv().is_err(),
        "pre-snapshot events must be superseded"
    );
    service.direct("a", "radio.response", json!({}));
    service.broadcast("health", json!({}));
    assert_eq!(a.recv().unwrap()["sequence"], 1);
    assert_eq!(a.recv().unwrap()["sequence"], 2);
    assert_eq!(b.recv().unwrap()["sequence"], 1);
    assert!(
        service.bootstrap("a").is_err(),
        "a second snapshot must not replay pending older events"
    );
    worker.join().unwrap();
}

#[test]
fn concurrent_direct_broadcast_and_bootstrap_have_one_ordered_peer_stream() {
    let (service, worker) = fixture();
    let a = peer(&service, "a");
    let b = peer(&service, "b");
    service.bootstrap("a").unwrap();
    service.bootstrap("b").unwrap();
    let late = peer(&service, "late");
    let barrier = Arc::new(std::sync::Barrier::new(5));
    let mut producers = Vec::new();
    for source in 0..4 {
        let service = service.clone();
        let barrier = barrier.clone();
        producers.push(thread::spawn(move || {
            barrier.wait();
            for value in 0..32 {
                if value % 2 == 0 {
                    service.direct("a", "private", json!({"source":source,"value":value}));
                } else {
                    service.broadcast("public", json!({"source":source,"value":value}));
                }
            }
        }));
    }
    barrier.wait();
    let snapshot = service.bootstrap("late").unwrap();
    for producer in producers {
        producer.join().unwrap();
    }
    let frames_a = a.try_iter().collect::<Vec<_>>();
    let frames_b = b.try_iter().collect::<Vec<_>>();
    assert_eq!(frames_a.len(), 128);
    assert_eq!(frames_b.len(), 64);
    for (offset, frame) in frames_a.iter().enumerate() {
        assert_eq!(frame["sequence"], (offset + 1) as u64);
    }
    for (offset, frame) in frames_b.iter().enumerate() {
        assert_eq!(frame["sequence"], (offset + 1) as u64);
    }
    let boundary = snapshot["sequence"].as_u64().unwrap();
    for (offset, frame) in late.try_iter().enumerate() {
        assert_eq!(frame["sequence"], boundary + (offset as u64) + 1);
    }
    worker.join().unwrap();
}
