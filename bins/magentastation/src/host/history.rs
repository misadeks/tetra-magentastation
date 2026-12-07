use super::{ipc, service::Service};
use std::collections::HashMap;
use tetra_entities::{
    ms_interface::CallSnapshot,
    net_control::{ControlCommand, ControlResponse},
    net_telemetry::{
        TelemetryEvent,
        channel::{CallChange, RecordingEvent},
    },
};
use tetra_station::{Result, Store, shared::*};

struct Pending {
    attempt_id: String,
    generation: String,
    read_report: bool,
}

#[derive(Default)]
pub struct History {
    calls: HashMap<(u64, u16), CallRecord>,
    pending: HashMap<String, Pending>,
    references: HashMap<u64, u16>,
}

pub fn time(service: &Service, observed: u64) -> EventTime {
    EventTime {
        boot_id: service.lifetime.clone(),
        monotonic_ms: observed,
        utc_ms: None,
        clock_quality: ClockQuality::Unknown,
    }
}

impl History {
    pub fn recover(&mut self, store: &mut Store, service: &Service) -> Result<()> {
        let observed = time(service, ipc::monotonic_ms());
        store.quarantine_inflight(&observed)?;
        store.interrupt_open_calls(&observed)?;
        store.record_gap(&RecordingGap {
            started: observed,
            ended: None,
            known_dropped: None,
            unknown_tail: true,
            reason: "previous host shutdown/power-loss tail cannot be proven complete".into(),
        })?;
        Ok(())
    }

    pub fn gap(&mut self, store: &mut Store, service: &Service, count: Option<u64>, reason: &str) -> Result<()> {
        let now = time(service, ipc::monotonic_ms());
        store.record_gap(&RecordingGap {
            started: now.clone(),
            ended: Some(now),
            known_dropped: count,
            unknown_tail: count.is_none(),
            reason: reason.into(),
        })?;
        Ok(())
    }

    pub fn interrupted(&mut self, store: &mut Store, service: &Service, generation: u64, reason: &str) -> Result<()> {
        let observed = time(service, ipc::monotonic_ms());
        store.quarantine_inflight(&observed)?;
        let keys = self
            .calls
            .keys()
            .filter(|(candidate, _)| *candidate == generation)
            .copied()
            .collect::<Vec<_>>();
        for key in keys {
            if let Some(mut record) = self.calls.remove(&key)
                && let Some(body) = record.body.as_mut()
            {
                body.ended = Some(observed.clone());
                body.interrupted = true;
                body.end_reason = Some(reason.into());
                store.update_call(&record.id, record.version, body)?;
            }
        }
        self.pending
            .retain(|_, attempt| attempt.generation != format!("{}:{generation}", service.lifetime));
        self.gap(store, service, None, reason)
    }

    pub fn record(&mut self, store: &mut Store, service: &Service, generation: u64, event: RecordingEvent, observed_ms: u64) -> Result<()> {
        let observed = time(service, observed_ms);
        match event {
            RecordingEvent::SdsReport {
                peer,
                group,
                protocol_id,
                reference,
                status,
                short,
                acknowledgement,
            } => {
                if acknowledgement {
                    return Ok(());
                }
                let report = match status {
                    0 => Some(RemoteReport::Delivered),
                    2 => Some(RemoteReport::Read),
                    0x50..=0x5f => Some(RemoteReport::Rejected),
                    _ => None,
                };
                if !group
                    && let Some(report) = report
                    && store.match_remote_report(peer, reference, protocol_id, report, &observed)?
                {
                    return Ok(());
                }
                store.append_incoming(&MessageBody {
                    kind: MessageKind::UnmatchedTlsdsReport,
                    peer: Some(peer),
                    destination: None,
                    group,
                    mcc: None,
                    mnc: None,
                    pid: protocol_id,
                    sds_reference: Some(reference),
                    report_status: Some(status),
                    delivery_report_request: None,
                    payload: vec![reference, status, u8::from(short)],
                    bit_length: 24,
                    observed,
                })?;
                Ok(())
            }
            RecordingEvent::Telemetry { payload } => self.telemetry(store, service, generation, payload, observed),
            RecordingEvent::Call {
                change,
                call_identifier,
                new_call_identifier,
                outgoing,
                snapshot,
            } => {
                let key = (generation, call_identifier);
                match change {
                    CallChange::Created => {
                        if let Some(snapshot) = snapshot {
                            self.create_call(store, service, generation, snapshot, observed, outgoing)?;
                        } else {
                            self.gap(store, service, None, "call creation has no semantic snapshot")?;
                        }
                    }
                    CallChange::Rekeyed => {
                        if let Some(mut record) = self.calls.remove(&key) {
                            if let Some(body) = record.body.as_mut() {
                                body.live_call_id = Some(new_call_identifier);
                            }
                            if let Some(body) = &record.body {
                                record = store.update_call(&record.id, record.version, body)?;
                            }
                            self.calls.insert((generation, new_call_identifier), record);
                        } else {
                            self.gap(store, service, None, "call rekey missing its original history boundary")?;
                        }
                    }
                    CallChange::Removed => {
                        if let Some(mut record) = self.calls.remove(&key)
                            && let Some(body) = record.body.as_mut()
                        {
                            body.ended = Some(observed);
                            body.end_reason
                                .get_or_insert_with(|| "call removed; no additional release cause observed".into());
                            store.update_call(&record.id, record.version, body)?;
                        }
                    }
                }
                Ok(())
            }
        }
    }

    fn create_call(
        &mut self,
        store: &mut Store,
        service: &Service,
        generation: u64,
        snapshot: CallSnapshot,
        observed: EventTime,
        outgoing: bool,
    ) -> Result<()> {
        let state = format!("{:?}", snapshot.state);
        let group = !matches!(format!("{:?}", snapshot.kind).as_str(), "Individual");
        let peer = if outgoing {
            snapshot.called_party_ssi
        } else {
            snapshot.calling_party_ssi
        };
        let body = CallBody {
            direction: if outgoing { Direction::Outgoing } else { Direction::Incoming },
            kind: if group { CallKind::Group } else { CallKind::Private },
            peer: if group { snapshot.calling_party_ssi } else { peer },
            group: if group { snapshot.called_party_ssi } else { None },
            started: observed.clone(),
            connected: if state == "CallActive" { Some(observed) } else { None },
            ended: None,
            end_reason: None,
            interrupted: false,
            live_call_id: Some(snapshot.call_identifier),
            engine_generation: Some(format!("{}:{generation}", service.lifetime)),
        };
        let record = store.append_call(&body)?;
        self.calls.insert((generation, snapshot.call_identifier), record);
        Ok(())
    }

    fn telemetry(
        &mut self,
        store: &mut Store,
        _service: &Service,
        generation: u64,
        payload: TelemetryEvent,
        observed: EventTime,
    ) -> Result<()> {
        let incoming = |peer, group, pid, payload, bit_length| MessageBody {
            kind: MessageKind::Unitdata,
            sds_reference: None,
            report_status: None,
            delivery_report_request: None,
            peer: Some(peer),
            destination: None,
            group,
            mcc: None,
            mnc: None,
            pid,
            payload,
            bit_length,
            observed: observed.clone(),
        };
        match payload {
            TelemetryEvent::TnsdsMessageIndication(ind) => {
                let mut body = incoming(
                    ind.calling_party_ssi,
                    ind.called_party_is_group,
                    Some(ind.protocol_id),
                    ind.user_data,
                    u32::from(ind.user_data_bits),
                );
                body.kind = MessageKind::SdsTl;
                body.sds_reference = Some(ind.message_reference);
                body.delivery_report_request = Some(ReportRequest::from_bits(ind.delivery_report_request.to_bits())?);
                store.append_incoming(&body)?;
            }
            TelemetryEvent::TnsdsUnitdataIndication(ind) => {
                store.append_incoming(&incoming(
                    ind.calling_party_ssi,
                    ind.called_party_is_group,
                    None,
                    ind.user_data.to_arr(),
                    u32::from(ind.user_data.length_bits()),
                ))?;
            }
            TelemetryEvent::TnsdsStatusIndication(ind) => {
                let mut body = incoming(ind.calling_party_ssi, false, None, ind.status_number.to_be_bytes().to_vec(), 16);
                body.kind = MessageKind::Status;
                store.append_incoming(&body)?;
            }
            TelemetryEvent::TnsdsReportIndication(ind) => {
                // RF reports contain no host generation. A late report cannot
                // prove which generation owned an eight-bit reference, so retain
                // it as unmatched evidence, never turn it into a sent/read claim.
                let mut body = incoming(
                    ind.calling_party_ssi,
                    false,
                    None,
                    vec![ind.message_reference, ind.delivery_status, u8::from(ind.short_form)],
                    24,
                );
                body.kind = MessageKind::UnmatchedTlsdsReport;
                body.sds_reference = Some(ind.message_reference);
                body.report_status = Some(ind.delivery_status);
                store.append_incoming(&body)?;
            }
            TelemetryEvent::TnccSetupConfirm { call_identifier, .. }
            | TelemetryEvent::TnccCompleteConfirm { call_identifier, .. }
            | TelemetryEvent::TnccCompleteIndication { call_identifier, .. } => {
                if let Some(record) = self.calls.get_mut(&(generation, call_identifier))
                    && let Some(body) = record.body.as_mut()
                    && body.connected.is_none()
                {
                    body.connected = Some(observed);
                    *record = store.update_call(&record.id, record.version, body)?;
                }
            }
            TelemetryEvent::TnccReleaseIndication {
                call_identifier,
                indication,
            } => {
                if let Some(record) = self.calls.get_mut(&(generation, call_identifier))
                    && let Some(body) = record.body.as_mut()
                {
                    body.end_reason = Some(format!("TnccReleaseIndication: {indication:?}"));
                    *record = store.update_call(&record.id, record.version, body)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    pub fn dispatch(&mut self, store: &mut Store, service: &Service) -> Result<()> {
        let engine = service.supervisor.snapshot();
        if engine.state != "ready" {
            return Ok(());
        }
        if self.pending.len() >= 128 {
            return Ok(());
        }
        for message in store.queued_outgoing(4)? {
            if self.pending.len() >= 128 {
                break;
            }
            let next = self.references.entry(engine.generation).or_default();
            let reference = *next as u8;
            *next = (*next + 1) % 256;
            let generation = format!("{}:{}", service.lifetime, engine.generation);
            let observed = time(service, ipc::monotonic_ms());
            let body = match message.body {
                Some(body)
                    if body.destination.or(body.peer).is_some()
                        && body.kind == MessageKind::SdsTl
                        && body.bit_length <= 2023
                        && body.pid.is_some_and(|pid| pid >= 128) =>
                {
                    body
                }
                _ => {
                    let reason = "queued work does not contain a supported complete SDS-TL submission";
                    store.reject_queued(&message.id, reason, &observed)?;
                    service.broadcast(
                        "messages.rejected",
                        serde_json::json!({"id":message.id,"reason":reason,"state":"admission_rejected"}),
                    );
                    continue;
                }
            };
            let requested_reports = body.delivery_report_request.unwrap_or_default().bits();
            let dispatch = if requested_reports != 0 {
                store.begin_reported_dispatch(&message.id, &observed, &generation)
            } else {
                store.begin_dispatch(&message.id, &observed, &generation)
            };
            let attempt = match dispatch {
                Ok(attempt) => attempt,
                Err(tetra_station::Error::TooLate) => continue,
                Err(error @ (tetra_station::Error::Quota(_) | tetra_station::Error::Validation(_))) => {
                    let reason = error
                        .to_string()
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(480)
                        .collect::<String>();
                    store.reject_queued(&message.id, &reason, &observed)?;
                    service.broadcast(
                        "messages.rejected",
                        serde_json::json!({"id":message.id,"reason":reason,"state":"admission_rejected"}),
                    );
                    continue;
                }
                Err(error) => return Err(error),
            };
            let payload = ControlCommand::TnsdsSendMessage {
                handle: 0,
                request: tetra_saps::tnsds::TnsdsMessageRequest {
                    called_party_ssi: body
                        .destination
                        .or(body.peer)
                        .ok_or_else(|| tetra_station::Error::Validation("outgoing message has no destination".into()))?,
                    called_party_is_group: body.group,
                    protocol_id: body
                        .pid
                        .ok_or_else(|| tetra_station::Error::Validation("queued SDS-TL protocol identifier is unavailable".into()))?,
                    delivery_report_request: tetra_saps::tnsds::DeliveryReportRequest::from_bits(requested_reports),
                    message_reference: attempt.evidence.remote_reference.unwrap_or(reference),
                    user_data: body.payload,
                    user_data_bits: body.bit_length as u16,
                },
            };
            self.pending.insert(
                attempt.id.clone(),
                Pending {
                    attempt_id: attempt.id.clone(),
                    generation: generation.clone(),
                    read_report: false,
                },
            );
            if let Err(reason) = service.supervisor.send_for(
                engine.generation,
                ipc::ToEngine::Submit {
                    id: attempt.id.clone(),
                    payload,
                    report_protocol: None,
                },
            ) {
                store.record_dispatch_unknown(&attempt.id, &reason, &observed)?;
                self.pending.remove(&attempt.id);
                break;
            }
        }
        if !engine
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime["registration_state"] == "Registered" && runtime["service_status"] == "InService")
        {
            return Ok(());
        }
        for report in store.queued_read_reports(4)? {
            if self.pending.len() >= 128 {
                break;
            }
            let generation = format!("{}:{}", service.lifetime, engine.generation);
            store.begin_read_report(&report.message_id, &generation)?;
            let id = format!("read-report-{}", report.message_id);
            self.pending.insert(
                id.clone(),
                Pending {
                    attempt_id: report.message_id.clone(),
                    generation,
                    read_report: true,
                },
            );
            if let Err(reason) = service.supervisor.send_for(
                engine.generation,
                ipc::ToEngine::Submit {
                    id: id.clone(),
                    payload: ControlCommand::TnsdsSendReport {
                        handle: 0,
                        request: tetra_saps::tnsds::TnsdsReportRequest {
                            called_party_ssi: report.destination,
                            message_reference: report.reference,
                            delivery_status: 2,
                        },
                    },
                    report_protocol: Some(report.protocol_id),
                },
            ) {
                store.read_report_unknown(&report.message_id, &reason)?;
                self.pending.remove(&id);
                break;
            }
        }
        Ok(())
    }

    pub fn response(&mut self, store: &mut Store, service: &Service, id: &str, payload: ControlResponse) -> Result<bool> {
        let Some(pending) = self.pending.remove(id) else {
            return Ok(false);
        };
        let observed = time(service, ipc::monotonic_ms());
        if pending.read_report {
            match payload {
                ControlResponse::TnsdsAck { handle, accepted, detail } => {
                    store.complete_read_report(
                        &pending.attempt_id,
                        &pending.generation,
                        Some(u64::from(handle)),
                        if accepted {
                            None
                        } else {
                            Some(detail.as_deref().unwrap_or("radio rejected read receipt"))
                        },
                    )?;
                }
                _ => store.read_report_unknown(&pending.attempt_id, "unexpected read-report admission response")?,
            }
            return Ok(true);
        }
        match payload {
            ControlResponse::TnsdsAck {
                handle, accepted: true, ..
            } => {
                store.record_admitted(&pending.attempt_id, &pending.generation, u64::from(handle), None, &observed)?;
            }
            ControlResponse::TnsdsAck {
                handle,
                accepted: false,
                detail,
            } => {
                store.record_admission_rejected(
                    &pending.attempt_id,
                    &pending.generation,
                    u64::from(handle),
                    detail.as_deref().unwrap_or("radio rejected local admission"),
                    &observed,
                )?;
            }
            _ => {
                store.record_dispatch_unknown(&pending.attempt_id, "unexpected response to SDS admission", &observed)?;
            }
        }
        Ok(true)
    }

    pub fn rejected(&mut self, store: &mut Store, service: &Service, id: &str, reason: &str) -> Result<bool> {
        let Some(pending) = self.pending.remove(id) else {
            return Ok(false);
        };
        if pending.read_report {
            store.read_report_unknown(&pending.attempt_id, reason)?;
        } else {
            store.record_dispatch_unknown(&pending.attempt_id, reason, &time(service, ipc::monotonic_ms()))?;
        }
        Ok(true)
    }
}
