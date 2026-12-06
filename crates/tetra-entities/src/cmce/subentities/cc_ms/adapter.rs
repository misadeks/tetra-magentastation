//! Platform/SAP value conversion. No call-state or timer decisions live here.
use super::*;
use tetra_ms_core::cmce::{BasicService, CmceAction, CmceError, CmceEvent, CmceNotice, NoticeKind};
use tetra_ms_types::{BitView, PackedBits};

pub(super) fn basic_to_core(value: &BasicServiceInformation) -> Result<BasicService, CmceError> {
    let parameter = match (value.circuit_mode_type, value.slots_per_frame, value.speech_service) {
        (CircuitModeType::TchS, None, Some(speech)) => speech,
        (mode, Some(slots), None) if mode != CircuitModeType::TchS => slots,
        _ => return Err(CmceError::InvalidValue),
    };
    if parameter > 3 {
        return Err(CmceError::InvalidValue);
    }
    Ok(BasicService {
        circuit_mode: value.circuit_mode_type as u8,
        encrypted: value.encryption_flag,
        communication: value.communication_type as u8,
        parameter,
    })
}
pub(super) fn basic_from_core(value: BasicService) -> BasicServiceInformation {
    BasicServiceInformation {
        circuit_mode_type: CircuitModeType::try_from(u64::from(value.circuit_mode)).expect("portable mode"),
        encryption_flag: value.encrypted,
        communication_type: CommunicationType::try_from(u64::from(value.communication)).expect("portable communication type"),
        slots_per_frame: (value.circuit_mode != 0).then_some(value.parameter),
        speech_service: (value.circuit_mode == 0).then_some(value.parameter),
    }
}
fn timeout(value: u8) -> CallTimeout {
    CallTimeout::try_from(u64::from(value)).expect("portable call timeout")
}
fn setup(value: u8) -> CallTimeoutSetupPhase {
    CallTimeoutSetupPhase::try_from(u64::from(value)).expect("portable setup timeout")
}
fn grant(value: u8) -> TransmissionGrant {
    TransmissionGrant::try_from(u64::from(value)).expect("portable grant")
}
fn field(span: Option<tetra_ms_core::cmce::downlink::Span>, bits: BitView<'_>, id: u64) -> Option<Type3FieldGeneric> {
    let view = span?.view(bits).ok()?;
    let data = PackedBits::from_view(view).ok()?;
    Some(Type3FieldGeneric {
        field_id: id,
        len: usize::from(data.len()),
        data: data.as_bytes().to_vec(),
    })
}
fn bitbuffer(bits: &PackedBits) -> BitBuffer {
    let mut buffer = BitBuffer::new_autoexpand(usize::from(bits.len()));
    for offset in 0..bits.len() {
        buffer.write_bit(bits.view().read(offset, 1).expect("portable bits") as u8);
    }
    buffer.seek(0);
    buffer
}
#[derive(Clone, Copy)]
struct CreationIdentity {
    id: u16,
    called: u32,
    calling: Option<u32>,
    outgoing: bool,
}

impl CcMsSubentity {
    pub(super) fn dispatch(&mut self, queue: &mut MessageQueue, event: CmceEvent<'_>) -> bool {
        let called_party = if let CmceEvent::Downlink { sdu, route } = &event {
            tetra_ms_core::cmce::downlink::decode(*sdu).ok().and_then(|fields| {
                if matches!(fields.kind, 0..=2) && !self.core.calls.contains_key(&fields.id) {
                    self.core.pending_originations.iter().last().map(|pending| CreationIdentity {
                        id: fields.id,
                        called: pending.called_party.ssi,
                        calling: self.core.own_issi,
                        outgoing: true,
                    })
                } else if fields.kind == 7 {
                    Some(CreationIdentity {
                        id: fields.id,
                        called: route.main_address.ssi,
                        calling: fields.speaker,
                        outgoing: false,
                    })
                } else {
                    None
                }
            })
        } else {
            None
        };
        let accepted = match self.core.push_event(self.core.dltime, event) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(?error, "CMCE event rejected");
                false
            }
        };
        self.drain_actions_with_identity(queue, if accepted { called_party } else { None });
        accepted
    }
    pub(super) fn drain_actions(&mut self, queue: &mut MessageQueue) {
        self.drain_actions_with_identity(queue, None);
    }

    fn drain_actions_with_identity(&mut self, queue: &mut MessageQueue, creation: Option<CreationIdentity>) {
        let mut next_origination = None;
        while let Some(action) = self.core.pop_action() {
            match action {
                CmceAction::TrackOriginationTransfer(transfer) => next_origination = Some(transfer),
                CmceAction::UplinkSuppressed { route } => {
                    tracing::info!(?route, "CMCE receive-only admission suppressed uplink");
                }
                CmceAction::Uplink {
                    sdu,
                    route,
                    stealing,
                    repeats,
                } => {
                    let tx_reporter = next_origination.take().map(|transfer| {
                        let slot = &mut self.origination_reporters[usize::from(transfer.disconnect)];
                        if let Some((_, old)) = slot.take() {
                            old.request_cancel();
                        }
                        let reporter = tetra_core::TxReporter::new();
                        *slot = Some((transfer, reporter.clone()));
                        reporter
                    });
                    queue.push_back(SapMsg {
                        sap: Sap::LcmcSap,
                        src: TetraEntity::Cmce,
                        dest: TetraEntity::Mle,
                        msg: SapMsgInner::LcmcMleUnitdataReq(LcmcMleUnitdataReq {
                            sdu: bitbuffer(&sdu),
                            handle: route.handle,
                            endpoint_id: route.endpoint_id,
                            link_id: route.link_id,
                            layer2service: Layer2Service::Todo,
                            pdu_prio: 0,
                            layer2_qos: 0,
                            stealing_permission: stealing,
                            stealing_repeats_flag: repeats,
                            main_address: route.main_address,
                            chan_alloc: None,
                            tx_reporter,
                        }),
                    });
                }
                CmceAction::Configure {
                    id,
                    route,
                    basic,
                    mut state,
                } => {
                    if self.require_tx_intent && !self.tx_intent.contains(&id) {
                        state.tx_grant = false;
                        if let Some(call) = self.core.calls.get_mut(&id) {
                            call.pending_tx_request = false;
                            if call.tx_grant_state == MsTxGrantState::GrantedSelf {
                                call.tx_grant_state = MsTxGrantState::None;
                            }
                            call.last_uplane = Some(state);
                        }
                    }
                    if !state.switch_u_plane || !state.tx_grant {
                        self.audio.remove(&id);
                    }
                    queue.push_back(SapMsg {
                        sap: Sap::LcmcSap,
                        src: TetraEntity::Cmce,
                        dest: TetraEntity::Mle,
                        msg: SapMsgInner::LcmcMleConfigureReq(LcmcMleConfigureReq {
                            endpoint_id: route.endpoint_id,
                            chan_change_accepted: None,
                            chan_change_handle: 0 as Todo,
                            call_release: if state.switch_u_plane { None } else { Some(0 as Todo) },
                            encryption_flag: basic.encrypted,
                            circuit_mode_type: basic_from_core(basic).circuit_mode_type,
                            add_temp_gssi: None,
                            del_temp_gssi: None,
                            simplex_duplex: state.simplex_duplex,
                            tx_grant: state.tx_grant,
                            switch_u_plane: state.switch_u_plane,
                        }),
                    });
                }
                CmceAction::Notify(notice) => self.emit_notice(notice),
                CmceAction::Speech(_) => {}
                CmceAction::Call { change, id, new_id } => {
                    use tetra_ms_core::cmce::CallChange;
                    match change {
                        CallChange::Created => {
                            self.audio.remove(&id);
                            self.tx_intent.remove(&id);
                            self.called_parties.remove(&id);
                            self.outgoing_calls.remove(&id);
                            if let Some(identity) = creation.filter(|identity| identity.id == id) {
                                self.called_parties.insert(id, (identity.called, identity.calling));
                                if identity.outgoing {
                                    self.outgoing_calls.insert(id);
                                }
                            }
                        }
                        CallChange::Rekeyed => {
                            let audio = self.audio.remove(&id);
                            self.audio.remove(&new_id);
                            if let Some(audio) = audio {
                                self.audio.insert(new_id, audio);
                            }
                            let tx = self.tx_intent.remove(&id);
                            self.tx_intent.remove(&new_id);
                            if tx {
                                self.tx_intent.insert(new_id);
                            }
                            let parties = self.called_parties.remove(&id);
                            self.called_parties.remove(&new_id);
                            if let Some(parties) = parties {
                                self.called_parties.insert(new_id, parties);
                            }
                            let outgoing = self.outgoing_calls.remove(&id);
                            self.outgoing_calls.remove(&new_id);
                            if outgoing {
                                self.outgoing_calls.insert(new_id);
                            }
                        }
                        CallChange::Removed => {}
                    }
                    if let Some(sink) = &self.telemetry {
                        use crate::net_telemetry::channel::{CallChange as RecordChange, RecordingEvent};
                        let record_change = match change {
                            CallChange::Created => RecordChange::Created,
                            CallChange::Removed => RecordChange::Removed,
                            CallChange::Rekeyed => RecordChange::Rekeyed,
                        };
                        let snapshot = self
                            .interface_calls()
                            .0
                            .into_iter()
                            .find(|call| call.call_identifier == if matches!(change, CallChange::Rekeyed) { new_id } else { id });
                        sink.record(RecordingEvent::Call {
                            change: record_change,
                            call_identifier: id,
                            new_call_identifier: new_id,
                            outgoing: self
                                .outgoing_calls
                                .contains(&if matches!(change, CallChange::Rekeyed) { new_id } else { id }),
                            snapshot,
                        });
                    }
                    if matches!(change, CallChange::Removed) {
                        self.audio.remove(&id);
                        self.tx_intent.remove(&id);
                        self.called_parties.remove(&id);
                        self.outgoing_calls.remove(&id);
                    }
                }
            }
            self.audio
                .retain(|id, _| self.core.calls.get(id).is_some_and(|call| call.accepts_uplink()));
        }
        self.retire_origination_reporters();
    }

    fn retire_origination_reporters(&mut self) {
        let current = self.core.origination_transfer();
        for slot in &mut self.origination_reporters {
            if slot.as_ref().is_some_and(|(transfer, _)| Some(*transfer) != current)
                && let Some((_, reporter)) = slot.take()
            {
                reporter.request_cancel();
            }
        }
    }

    pub(super) fn poll_origination_reports(&mut self, queue: &mut MessageQueue, time: tetra_ms_types::TdmaTime) {
        self.retire_origination_reporters();
        for index in 0..self.origination_reporters.len() {
            let Some((transfer, reporter)) = self.origination_reporters[index].clone() else {
                continue;
            };
            let cause = match reporter.get_state() {
                tetra_core::TxState::Discarded => 8,
                tetra_core::TxState::Lost => 15,
                tetra_core::TxState::Acknowledged => {
                    self.origination_reporters[index] = None;
                    continue;
                }
                _ => continue,
            };
            match self.core.push_event(time, CmceEvent::OriginationFailed { transfer, cause }) {
                Ok(()) => {
                    tracing::warn!(
                        token = transfer.token,
                        disconnect = transfer.disconnect,
                        cause,
                        "CMCE originating transfer failed"
                    );
                    self.origination_reporters[index] = None;
                }
                Err(error) => tracing::warn!(?error, "CMCE originating failure could not be processed"),
            }
            self.drain_actions(queue);
        }
    }
    fn emit_notice(&self, notice: CmceNotice) {
        let p = notice.fields;
        let id = notice.id;
        let basic = basic_from_core(notice.basic);
        let offered = p.basic.and_then(|basic| tncc_basic_from_pdu(&basic_from_core(basic)));
        let notification = p.notification;
        let permission = tncc::TransmissionRequestPermission::from_bool(!p.permission_denied);
        let external = field(p.external, notice.sdu.view(), 2);
        let event = match notice.kind {
            NoticeKind::Setup => {
                let Some(basic) = tncc_basic_from_pdu(&basic) else { return };
                TelemetryEvent::TnccSetupIndication {
                    call_identifier: id,
                    indication: Box::new(tncc::TnccSetupIndication {
                        basic_service_information: basic,
                        call_priority: p
                            .priority
                            .and_then(tncc::CallPriority::from_raw)
                            .unwrap_or(tncc::CallPriority::PriorityNotDefined),
                        call_time_out: tncc_call_timeout(timeout(p.timeout.unwrap_or(0))),
                        called_party_ssi: notice.called_party,
                        called_party_extension: None,
                        calling_party_ssi: p.speaker,
                        calling_party_extension: p.extension,
                        external_subscriber_number_calling: decode_external_subscriber_number(&external),
                        clir_control: None,
                        hook_method_selection: tncc::HookMethodSelection::from_bool(p.hook),
                        notification_indicator: notification,
                        simplex_duplex_selection: tncc::SimplexDuplexSelection::from_bool(p.duplex),
                        transmission_grant: tncc_transmission_grant(grant(notice.grant)),
                        transmission_request_permission: permission,
                    }),
                }
            }
            NoticeKind::Proceed => TelemetryEvent::TnccProceedIndication {
                call_identifier: id,
                indication: tncc::TnccProceedIndication {
                    basic_service_information_offered: offered,
                    call_status: p.call_status.and_then(tncc_call_status_raw),
                    hook_method: Some(tncc::HookMethodSelection::from_bool(p.hook)),
                    notification_indicator: notification,
                    simplex_duplex: Some(tncc::SimplexDuplexSelection::from_bool(p.duplex)),
                },
            },
            NoticeKind::Alert => TelemetryEvent::TnccAlertIndication {
                call_identifier: id,
                indication: tncc::TnccAlertIndication {
                    basic_service_information_offered: offered,
                    call_queued: Some(if p.queued {
                        tncc::CallQueued::CallIsQueued
                    } else {
                        tncc::CallQueued::CallIsNotQueued
                    }),
                    call_time_out_set_up_phase: tncc_setup_timeout(setup(p.setup_timeout.unwrap_or(0))),
                    notification_indicator: notification,
                    simplex_duplex: tncc::SimplexDuplexSelection::from_bool(p.duplex),
                },
            },
            NoticeKind::SetupConfirm => {
                let Some(basic) = tncc_basic_from_pdu(&basic) else { return };
                TelemetryEvent::TnccSetupConfirm {
                    call_identifier: id,
                    confirm: Box::new(tncc::TnccSetupConfirm {
                        basic_service_information: basic,
                        call_priority: p.priority.and_then(tncc::CallPriority::from_raw),
                        call_ownership: if p.ownership.unwrap_or(false) {
                            tncc::CallOwnership::ACallOwner
                        } else {
                            tncc::CallOwnership::NotACallOwner
                        },
                        call_amalgamation: tncc::CallAmalgamation::CallNotAmalgamated,
                        call_time_out: tncc_call_timeout(timeout(p.timeout.unwrap_or(0))),
                        hook_method_selection: tncc::HookMethodSelection::from_bool(p.hook),
                        notification_indicator: notification,
                        simplex_duplex_selection: tncc::SimplexDuplexSelection::from_bool(p.duplex),
                        transmission_grant: tncc_transmission_grant(grant(notice.grant)),
                        transmission_request_permission: permission,
                    }),
                }
            }
            NoticeKind::CompleteConfirm => TelemetryEvent::TnccCompleteConfirm {
                call_identifier: id,
                confirm: tncc::TnccCompleteConfirm {
                    call_time_out: tncc_call_timeout(timeout(notice.timeout)),
                    notification_indicator: notification,
                    transmission_grant: tncc_transmission_grant(grant(notice.grant)),
                    transmission_request_permission: permission,
                    transmission_status: tncc_transmission_status_from_grant(grant(notice.grant)),
                },
            },
            NoticeKind::TxConfirm => TelemetryEvent::TnccTxConfirm {
                call_identifier: id,
                confirm: tncc::TnccTxConfirm {
                    encryption_flag: tncc::EncryptionFlag::from_bool(p.encrypted),
                    transmit_request_permission: permission,
                    transmission_status: tncc_transmission_status_from_grant(grant(notice.grant)),
                },
            },
            NoticeKind::TxGranted | NoticeKind::TxCeased | NoticeKind::TxWait | NoticeKind::TxContinue | NoticeKind::TxInterrupt => {
                let floor = matches!(notice.kind, NoticeKind::TxGranted | NoticeKind::TxInterrupt);
                let status = match notice.kind {
                    NoticeKind::TxCeased => tncc::TransmissionStatus::TransmissionCeased,
                    NoticeKind::TxWait => tncc::TransmissionStatus::TransmissionWait,
                    NoticeKind::TxContinue if !p.resume => tncc::TransmissionStatus::TransmissionCeased,
                    NoticeKind::TxContinue => tncc::TransmissionStatus::TransmissionGranted,
                    NoticeKind::TxInterrupt => tncc::TransmissionStatus::TransmissionInterrupt,
                    _ => tncc_transmission_status_from_grant(grant(notice.grant)),
                };
                TelemetryEvent::TnccTxIndication {
                    call_identifier: id,
                    indication: tncc::TnccTxIndication {
                        encryption_flag: tncc::EncryptionFlag::from_bool(p.encrypted && notice.kind == NoticeKind::TxGranted),
                        notification_indicator: notification,
                        transmitting_party_ssi: if floor { notice.speaker } else { None },
                        transmitting_party_extension: if floor { p.extension } else { None },
                        external_subscriber_number: if floor {
                            decode_external_subscriber_number(&external)
                        } else {
                            None
                        },
                        transmit_request_permission: permission,
                        transmission_status: status,
                    },
                }
            }
            NoticeKind::ReleaseIndication => TelemetryEvent::TnccReleaseIndication {
                call_identifier: id,
                indication: tncc::TnccReleaseIndication {
                    disconnect_cause: tncc_disconnect_cause(DisconnectCause::try_from(u64::from(p.cause)).expect("portable cause")),
                    notification_indicator: notification,
                },
            },
            NoticeKind::ReleaseConfirm => TelemetryEvent::TnccReleaseConfirm {
                call_identifier: id,
                confirm: tncc::TnccReleaseConfirm {
                    disconnect_cause: tncc_disconnect_cause(DisconnectCause::try_from(u64::from(p.cause)).expect("portable cause")),
                    disconnect_status: tncc::DisconnectStatus::DisconnectionSuccessful,
                    notification_indicator: notification,
                },
            },
            NoticeKind::Info => {
                self.emit(TelemetryEvent::TnccNotifyIndication {
                    call_identifier: id,
                    indication: tncc::TnccNotifyIndication {
                        call_status: p.call_status.and_then(tncc_call_status_raw),
                        call_time_out_in_set_up_phase: p.setup_timeout.map(|v| tncc_setup_timeout(setup(v))),
                        call_time_out: p.timeout.map(|v| tncc_call_timeout(timeout(v))),
                        call_ownership: p.ownership.map(|v| {
                            if v {
                                tncc::CallOwnership::ACallOwner
                            } else {
                                tncc::CallOwnership::NotACallOwner
                            }
                        }),
                        notification_indicator: notification,
                        poll_response_percentage: p.poll_percentage,
                        poll_response_number: p.poll_number,
                        poll_response_addresses: None,
                        poll_request: Some(p.poll),
                    },
                });
                if let Some(indication) = field(p.dtmf, notice.sdu.view(), 1).as_ref().and_then(tncc_dtmf_indication_from_ie) {
                    self.emit(TelemetryEvent::TnccDtmfIndication {
                        call_identifier: id,
                        indication,
                    });
                }
                return;
            }
        };
        self.emit(event);
    }
}
