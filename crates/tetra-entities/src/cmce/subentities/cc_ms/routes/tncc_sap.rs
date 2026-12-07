use super::*;

// TNCC-SAP (upper boundary) ingress route for CC-MS.
//
// The user application drives MS call control across the TNCC-SAP
// (TS 100 392-2 cl. 11.3.3): TNCC-SETUP / -TX / -RELEASE requests and the
// TNCC-SETUP response / TNCC-COMPLETE answer. These adapters translate each
// TNCC primitive into the Phase-1 CC engine's origination/answer/floor/release
// procedures; no call-control behaviour is duplicated here. This mirrors the
// cc_bs `routes/ra.rs` application-ingress route (the BS's network-side call
// control), keeping every CC ingress SAP under `routes/`.
impl CcMsSubentity {
    pub(crate) fn validate_tncc_options(
        priority: Option<tncc::AccessPriority>,
        stealing: Option<tncc::TrafficStealing>,
    ) -> Result<(), String> {
        if priority.is_some_and(|priority| priority != tncc::AccessPriority::LowPriority) {
            return Err("non-default TNCC access priority is not implemented".into());
        }
        if stealing.is_some() {
            return Err("explicit TNCC traffic-stealing policy is not implemented; omit traffic_stealing".into());
        }
        Ok(())
    }

    fn validate_speech_service(basic: &tncc::TnccBasicServiceInformation) -> Result<BasicServiceInformation, String> {
        if basic.circuit_mode_service != tncc::CircuitModeService::SpeechService {
            return Err("circuit-mode data calls are not implemented".into());
        }
        if basic.encryption_flag != tncc::EncryptionFlag::ClearEndToEndTransmission {
            return Err("end-to-end encrypted calls are not implemented".into());
        }
        if basic.data_service.is_some() || basic.data_call_capacity.is_some() {
            return Err("speech calls must not contain data service parameters".into());
        }
        pdu_basic_from_tncc(basic)
    }

    fn supported_basic(basic: &tncc::TnccBasicServiceInformation) -> Result<tetra_ms_core::cmce::BasicService, String> {
        let basic = Self::validate_speech_service(basic)?;
        adapter::basic_to_core(&basic).map_err(|error| format!("invalid basic service: {error:?}"))
    }

    fn accepted_options(result: Result<(), String>) -> bool {
        if let Err(reason) = result {
            tracing::warn!(%reason, "TNCC request rejected");
            false
        } else {
            true
        }
    }

    /// TNCC-SETUP request (Table 11.8, cl. 11.3.3.8) adapter: build U-SETUP
    /// through the Phase-1 CC engine; no call-control behaviour is duplicated.
    pub fn handle_tncc_setup_request(&mut self, queue: &mut MessageQueue, request: &tncc::TnccSetupRequest) -> Result<(), String> {
        Self::validate_tncc_options(request.access_priority, request.traffic_stealing)?;
        if request.call_priority != tncc::CallPriority::PriorityNotDefined {
            return Err("TNCC call priority and emergency/pre-emptive setup are not implemented".into());
        }
        if request
            .area_selection
            .is_some_and(|area| area != tncc::AreaSelection::AreaNotDefined)
        {
            return Err("TNCC area selection is not implemented".into());
        }
        if request
            .clir_control
            .is_some_and(|clir| clir != tncc::ClirControl::NotImplementedOrUseDefaultMode)
        {
            return Err("TNCC calling-party presentation control is not implemented".into());
        }
        if request.called_party_sna.is_some() || request.called_party_extension.is_some() {
            return Err("TNCC short-number and extended called-party addresses are not implemented".into());
        }
        if self.core.origination_transfer().is_some() {
            return Err("another outgoing call setup is pending; wait for its result or disconnect it using call identifier 0".into());
        }
        let Some(called_party_ssi) = request.called_party_ssi else {
            return Err("TNCC-SETUP request without called party SSI is not supported by this MS CC engine".to_string());
        };
        // An SSI (ISSI/GSSI) is a 24-bit identity (ETSI TS 100 392-2 cl. 7). A
        // value outside 1..=16777215 cannot be encoded into the Called party SSI
        // element (cl. 14.8.28) and previously panicked the whole stack while
        // serialising the U-SETUP. Reject it here so the TN gets a negative
        // TNCC-SETUP ack instead of the radio crashing.
        if called_party_ssi == 0 || called_party_ssi > 0xFF_FFFF {
            return Err(format!(
                "TNCC-SETUP called party SSI {called_party_ssi} is out of range (cl. 7: a 24-bit SSI is 1..=16777215)"
            ));
        }
        let basic = Self::supported_basic(&request.basic_service_information)?;
        match request.called_party_type_identifier {
            tncc::CalledPartyTypeIdentifier::Ssi => {
                let individual = request.basic_service_information.communication_type == tncc::CommunicationType::PointToPoint;
                if !individual
                    && (request.simplex_duplex_selection.as_bool()
                        || request.hook_method_selection.as_bool()
                        || request.external_subscriber_number_called.is_some())
                {
                    return Err("group setup supports simplex direct-through calls without external digits".into());
                }
                let external = request
                    .external_subscriber_number_called
                    .as_deref()
                    .map(tetra_ms_core::cmce::encode_external_number)
                    .transpose()
                    .map_err(|error| format!("invalid external number: {error:?}"))?;
                let accepted = self.dispatch(
                    queue,
                    tetra_ms_core::cmce::CmceEvent::Originate {
                        called: TetraAddress::new(called_party_ssi, if individual { SsiType::Issi } else { SsiType::Gssi }),
                        basic,
                        duplex: request.simplex_duplex_selection.as_bool(),
                        request_tx: request.request_to_transmit_send_data.as_bool(),
                        hook: request.hook_method_selection.as_bool(),
                        external: external.as_ref().map(|bits| bits.view()),
                    },
                );
                if accepted {
                    Ok(())
                } else {
                    Err("CMCE origination rejected (missing own identity, capacity or invalid wire values)".to_owned())
                }
            }
            tncc::CalledPartyTypeIdentifier::Sna | tncc::CalledPartyTypeIdentifier::Tsi => {
                Err("TNCC-SETUP SNA/TSI called-party addressing is not implemented by the Phase-1 engine".to_string())
            }
        }
    }

    /// TNCC-SETUP response adapter (Table 11.8, cl. 11.3.3.8) for the MT
    /// answer, per cl. 14.5.1.1.1. The signalling mode is dictated by the
    /// D-SETUP Hook method selection IE (cl. 14.8.23) stored on the call:
    /// on/off-hook → send U-ALERT and remain in MT-CALL-SETUP; direct set-up →
    /// send U-CONNECT immediately and start T301.
    pub fn handle_tncc_setup_response(
        &mut self,
        queue: &mut MessageQueue,
        call_identifier: u16,
        response: &tncc::TnccSetupResponse,
    ) -> bool {
        let options = Self::validate_tncc_options(response.access_priority, response.traffic_stealing).and_then(|()| {
            if response
                .clir_control
                .is_some_and(|clir| clir != tncc::ClirControl::NotImplementedOrUseDefaultMode)
            {
                Err("TNCC presentation control is not implemented".into())
            } else {
                Ok(())
            }
        });
        if !Self::accepted_options(options) {
            return false;
        }
        if self
            .call(call_identifier)
            .is_none_or(|call| call.state != MsCcState::MtCallSetup || call.hook_on_off != response.hook_method_selection.as_bool())
        {
            return Self::accepted_options(Err("TNCC answer must match the pending incoming call's hook method".into()));
        }
        let basic = match response.basic_service_information.as_ref().map(Self::supported_basic).transpose() {
            Ok(value) => value,
            Err(reason) => {
                Self::accepted_options(Err(reason));
                return false;
            }
        };
        self.dispatch(
            queue,
            tetra_ms_core::cmce::CmceEvent::Answer {
                id: call_identifier,
                basic,
                duplex: response.simplex_duplex_selection.as_bool(),
                complete: false,
            },
        )
    }

    /// TNCC-COMPLETE request adapter (Table 11.2, cl. 11.3.3.2): the on/off-hook
    /// called user has answered, so CC sends U-CONNECT and starts T301
    /// (cl. 14.5.1.1.1), remaining in MT-CALL-SETUP.
    pub fn handle_tncc_complete(&mut self, queue: &mut MessageQueue, call_identifier: u16, request: &tncc::TnccCompleteRequest) -> bool {
        if !Self::accepted_options(Self::validate_tncc_options(request.access_priority, request.traffic_stealing)) {
            return false;
        }
        if self
            .call(call_identifier)
            .is_none_or(|call| call.state != MsCcState::MtCallSetup || call.hook_on_off != request.hook_method.as_bool())
        {
            return Self::accepted_options(Err("TNCC completion must match the pending incoming call's hook method".into()));
        }
        let basic = match request
            .basic_service_information_offered
            .as_ref()
            .map(Self::supported_basic)
            .transpose()
        {
            Ok(value) => value,
            Err(reason) => {
                Self::accepted_options(Err(reason));
                return false;
            }
        };
        self.dispatch(
            queue,
            tetra_ms_core::cmce::CmceEvent::Answer {
                id: call_identifier,
                basic,
                duplex: request.simplex_duplex.as_bool(),
                complete: true,
            },
        )
    }

    /// TNCC-TX request adapter (Table 11.9).
    pub fn handle_tncc_tx_request(&mut self, queue: &mut MessageQueue, call_identifier: u16, request: tncc::TnccTxRequest) -> bool {
        if !Self::accepted_options(Self::validate_tncc_options(request.access_priority, request.traffic_stealing)) {
            return false;
        }
        if request.encryption_flag != tncc::EncryptionFlag::ClearEndToEndTransmission {
            return Self::accepted_options(Err("encrypted TNCC transmission is not implemented".into()));
        }
        match request.transmission_condition {
            tncc::TransmissionCondition::RequestToTransmit => {
                self.request_tx(queue, call_identifier, request.tx_demand_priority.into_raw())
            }
            tncc::TransmissionCondition::TransmissionCeased => self.cease_tx(queue, call_identifier),
        }
    }

    /// TNCC-RELEASE request adapter (Table 11.7).
    pub fn handle_tncc_release_request(
        &mut self,
        queue: &mut MessageQueue,
        call_identifier: u16,
        request: tncc::TnccReleaseRequest,
    ) -> Result<(), String> {
        Self::validate_tncc_options(request.access_priority, request.traffic_stealing)?;
        if request.disconnect_type == tncc::DisconnectType::LeaveCallTemporarily {
            return Err("temporary call leave/rejoin is not implemented".into());
        }
        if request.disconnect_type == tncc::DisconnectType::LeaveCallWithoutDisconnection
            && self.call(call_identifier).is_none_or(|call| call.kind == MsCallKind::Individual)
        {
            return Err("leaving without disconnection requires an existing group call".into());
        }
        let cause = pdu_disconnect_cause_from_tncc(request.disconnect_cause)?;
        let acted = match request.disconnect_type {
            tncc::DisconnectType::DisconnectCall => self.disconnect_call(queue, call_identifier, cause),
            tncc::DisconnectType::LeaveCallWithoutDisconnection | tncc::DisconnectType::LeaveCallTemporarily => {
                self.release_call(queue, call_identifier, cause)
            }
        };
        if acted {
            Ok(())
        } else {
            Err("unknown call identifier".to_string())
        }
    }
}
