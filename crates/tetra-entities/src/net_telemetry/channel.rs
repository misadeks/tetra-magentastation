use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use crate::net_telemetry::events::TelemetryEvent;

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RecordingEvent {
    SdsReport {
        peer: u32,
        group: bool,
        protocol_id: Option<u8>,
        reference: u8,
        status: u8,
        short: bool,
        acknowledgement: bool,
    },
    Telemetry {
        payload: TelemetryEvent,
    },
    Call {
        change: CallChange,
        call_identifier: u16,
        new_call_identifier: u16,
        outgoing: bool,
        snapshot: Option<crate::ms_interface::CallSnapshot>,
    },
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CallChange {
    Created,
    Removed,
    Rekeyed,
}

// ---------------------------------------------------------------------------
// TelemetrySink  (cloneable, push‑only handle given to entities)
//
// crossbeam Sender is Arc‑backed; cloning is a single atomic increment.
// send() is lock‑free — it claims a slot via atomic FAA and memcpys the
// TelemetryEvent into it.  Small events require zero heap allocation.
// Larger events should use a Box to keep the TelemetryEvent size small
// and avoid heap allocation on send.
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct TelemetrySink {
    tx: Sender<(Instant, TelemetryEvent)>,
    overflow: Arc<AtomicBool>,
    recording: Option<Sender<(Instant, RecordingEvent)>>,
    recording_dropped: Arc<std::sync::atomic::AtomicU64>,
}

impl TelemetrySink {
    /// Nonblocking bounded admission. Speech is lossy; critical loss sets an
    /// overflow marker so the unified gateway invalidates the controller.
    #[inline]
    pub fn send(&self, event: TelemetryEvent) {
        let critical = !matches!(event, TelemetryEvent::MsSpeechFrame { .. });
        if critical {
            self.record(RecordingEvent::Telemetry { payload: event.clone() });
        }
        self.publish(event, critical);
    }

    pub(crate) fn send_recorded(&self, event: TelemetryEvent, recording: RecordingEvent) {
        self.record(recording);
        self.publish(event, true);
    }

    fn publish(&self, event: TelemetryEvent, critical: bool) {
        if self.tx.try_send((Instant::now(), event)).is_err() && critical {
            self.overflow.store(true, Ordering::Release);
            tracing::warn!("Critical telemetry overflow: controller must resnapshot");
        }
    }

    pub fn record(&self, event: RecordingEvent) {
        if let Some(recording) = &self.recording
            && recording.try_send((Instant::now(), event)).is_err()
        {
            self.recording_dropped.fetch_add(1, Ordering::Relaxed);
        }
    }
}

// ---------------------------------------------------------------------------
// TelemetrySource  (receive side, owned by the Telemetry component)
// ---------------------------------------------------------------------------

pub struct TelemetrySource {
    rx: Receiver<(Instant, TelemetryEvent)>,
    overflow: Arc<AtomicBool>,
}

/// Result of a receive-with-timeout operation.
pub enum RecvEvent {
    /// A telemetry event was received.
    Event(TelemetryEvent),
    /// Timed out waiting — channel is still open.
    Timeout,
    /// All sinks were dropped — channel is closed.
    Closed,
}

impl TelemetrySource {
    pub fn take_overflow(&self) -> bool {
        self.overflow.swap(false, Ordering::AcqRel)
    }
    /// Blocking receive.  Returns `None` when all sinks have been dropped.
    pub fn recv(&self) -> Option<TelemetryEvent> {
        self.rx.recv().ok().map(|(_, event)| event)
    }

    /// Blocking receive with timeout, distinguishing timeout from channel close.
    pub fn recv_timeout(&self, timeout: Duration) -> RecvEvent {
        match self.rx.recv_timeout(timeout) {
            Ok((_, event)) => RecvEvent::Event(event),
            Err(RecvTimeoutError::Timeout) => RecvEvent::Timeout,
            Err(RecvTimeoutError::Disconnected) => RecvEvent::Closed,
        }
    }

    /// Non-blocking try_recv.
    pub fn try_recv(&self) -> Option<TelemetryEvent> {
        self.try_recv_timed().map(|(_, event)| event)
    }

    pub(crate) fn try_recv_timed(&self) -> Option<(Instant, TelemetryEvent)> {
        self.rx.try_recv().ok()
    }
}

// ---------------------------------------------------------------------------
// Channel constructor
// ---------------------------------------------------------------------------

/// Create a linked (sink, source) pair.
pub fn telemetry_channel() -> (TelemetrySink, TelemetrySource) {
    let (tx, rx) = bounded(256);
    let overflow = Arc::new(AtomicBool::new(false));
    (
        TelemetrySink {
            tx,
            overflow: overflow.clone(),
            recording: None,
            recording_dropped: Arc::default(),
        },
        TelemetrySource { rx, overflow },
    )
}

/// A separate semantic recording queue, populated before subscriber delivery.
/// The consumer must expose dropped records; this never blocks the RF thread.
pub struct RecordingSource {
    rx: Receiver<(Instant, RecordingEvent)>,
    dropped: Arc<std::sync::atomic::AtomicU64>,
}

impl RecordingSource {
    pub fn try_recv(&self) -> Option<(Instant, RecordingEvent)> {
        self.rx.try_recv().ok()
    }

    pub fn take_dropped(&self) -> u64 {
        self.dropped.swap(0, Ordering::AcqRel)
    }
}

pub fn recorded_telemetry_channel() -> (TelemetrySink, TelemetrySource, RecordingSource) {
    let (mut sink, source) = telemetry_channel();
    let (tx, rx) = bounded(512);
    sink.recording = Some(tx);
    let recording = RecordingSource {
        rx,
        dropped: sink.recording_dropped.clone(),
    };
    (sink, source, recording)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_precedes_lossy_subscriber_and_reports_its_own_overflow() {
        let (sink, source, recording) = recorded_telemetry_channel();
        for issi in 0..257 {
            sink.send(TelemetryEvent::MsRegistration { issi });
        }
        assert!(source.take_overflow());
        let recorded = std::iter::from_fn(|| recording.try_recv()).count();
        assert_eq!(recorded, 257, "subscriber overflow must not erase a semantic record");
        for issi in 0..513 {
            sink.record(RecordingEvent::Telemetry {
                payload: TelemetryEvent::MsRegistration { issi },
            });
        }
        assert_eq!(recording.take_dropped(), 1);
        assert_eq!(recording.take_dropped(), 0);
    }

    #[test]
    fn test_send_two_events() {
        let (sink, source) = telemetry_channel();

        sink.send(TelemetryEvent::MsRegistration { issi: 12345 });

        // Clone the sink (simulating a second entity) and send an Attach event
        let sink2 = sink.clone();
        sink2.send(TelemetryEvent::MsGroupAttach {
            issi: 12345,
            gssis: vec![1, 2, 3],
        });

        // Receive and verify
        let a = source.try_recv().expect("should receive Registration");
        assert!(matches!(a, TelemetryEvent::MsRegistration { issi: 12345 }));

        let b = source.try_recv().expect("should receive Attach");
        if let TelemetryEvent::MsGroupAttach { issi, gssis } = &b {
            assert_eq!(*issi, 12345);
            assert_eq!(*gssis, vec![1, 2, 3]);
        } else {
            panic!("expected Attach variant");
        }

        // No more items
        assert!(source.try_recv().is_none());
    }
}
