use super::*;
use tetra_ms_core::cmce::CmceEvent;
impl CcMsSubentity {
    pub fn new(telemetry: Option<TelemetrySink>) -> Self {
        Self {
            core: tetra_ms_core::cmce::CmceCore::new(),
            audio: std::collections::HashMap::new(),
            telemetry,
            require_tx_intent: false,
            tx_intent: std::collections::HashSet::new(),
            called_parties: std::collections::HashMap::new(),
            outgoing_calls: std::collections::HashSet::new(),
            origination_reporters: Default::default(),
        }
    }
    pub fn new_with_config(config: SharedConfig, telemetry: Option<TelemetrySink>) -> Self {
        let mut entity = Self::new(telemetry);
        entity.set_config(config);
        entity
    }
    pub fn set_telemetry(&mut self, telemetry: Option<TelemetrySink>) {
        self.telemetry = telemetry;
    }
    pub(super) fn emit(&self, event: TelemetryEvent) {
        if let Some(sink) = &self.telemetry {
            sink.send(event);
        }
    }
    pub fn set_config(&mut self, config: SharedConfig) {
        let own = config.config().ms.as_ref().map(|ms| ms.issi);
        if let Err(error) = self.core.push_event(self.core.dltime, CmceEvent::Identity(own)) {
            tracing::warn!(?error, "invalid CMCE identity");
        }
    }
    pub fn call(&self, id: u16) -> Option<&MsCall> {
        self.core.calls.get(&id)
    }
    pub fn call_count(&self) -> usize {
        self.core.calls.len()
    }
    pub fn pending_origination_count(&self) -> usize {
        self.core.pending_originations.len()
    }
    pub fn handle_break(&mut self, queue: &mut MessageQueue) {
        self.dispatch(queue, CmceEvent::Break);
    }
    pub fn handle_reopen(&mut self, queue: &mut MessageQueue) {
        self.dispatch(queue, CmceEvent::Reopen);
    }

    pub fn has_active_calls(&self) -> bool {
        !self.core.calls.is_empty() || !self.core.pending_originations.is_empty()
    }

    pub fn controller_lost(&mut self, queue: &mut MessageQueue) {
        self.require_tx_intent = true;
        self.tx_intent.clear();
        self.audio.clear();
        self.drain_actions(queue);
        if let Err(error) = self.core.abandon_origination() {
            tracing::warn!(?error, "could not retire controller-owned call setup");
        }
        self.drain_actions(queue);
        let calls: Vec<_> = self
            .core
            .calls
            .iter()
            .filter(|(_, call)| call.accepts_uplink() || call.pending_tx_request)
            .map(|(id, _)| *id)
            .collect();
        for id in calls {
            self.cease_tx(queue, id);
        }
        let receive_route = self
            .core
            .calls
            .iter()
            .find(|(_, call)| call.accepts_downlink() && call.tx_grant_state == MsTxGrantState::GrantedOther)
            .map(|(id, call)| (*id, call.current_speaker_ssi));
        if let Some((id, speaker)) = receive_route {
            if let Err(error) = self.core.apply_grant(id, TransmissionGrant::GrantedToOtherUser as u8, speaker) {
                tracing::warn!(?error, "Could not restore receive route after controller TX cleanup");
            }
            self.drain_actions(queue);
        }
    }

    pub fn interface_calls(&self) -> (Vec<crate::ms_interface::CallSnapshot>, usize) {
        let mut calls: Vec<_> = self
            .core
            .calls
            .iter()
            .map(|(id, call)| crate::ms_interface::CallSnapshot {
                call_identifier: *id,
                state: call.state,
                kind: call.kind,
                basic_service: tncc_basic_from_pdu(&adapter::basic_from_core(call.basic_service)),
                called_party_ssi: self.called_parties.get(id).map(|parties| parties.0),
                calling_party_ssi: self.called_parties.get(id).and_then(|parties| parties.1),
                current_speaker_ssi: call.current_speaker_ssi,
                floor: call.tx_grant_state,
                transmission_request_allowed: call.transmission_request_allowed,
                pending_tx_request: call.pending_tx_request,
                receive_active: call.accepts_downlink(),
                transmit_active: call.accepts_uplink() && (!self.require_tx_intent || self.tx_intent.contains(id)),
                duplex: call.simplex_duplex_selection,
            })
            .collect();
        calls.sort_by_key(|call| call.call_identifier);
        (calls, self.core.pending_originations.len())
    }
}
