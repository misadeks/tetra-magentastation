use super::{
    downlink::{self, Downlink},
    *,
};
use crate::{
    admission::{AdmissionError, AdmissionMode},
    queue::Queue,
};

pub const MAX_CALLS: usize = 16;
// Reserved C status slots remain stable; the engine admits one unidentified setup.
pub const MAX_ORIGINATIONS: usize = 16;
pub const MAX_ACTIONS: usize = 40;
pub const DEFAULT_BASIC: BasicService = BasicService {
    circuit_mode: 0,
    encrypted: false,
    communication: 1,
    parameter: 0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OriginationTransfer {
    pub token: u32,
    pub disconnect: bool,
}

#[derive(Clone, Copy)]
struct PendingSetup {
    token: u32,
    own: u32,
    deadline: TdmaTime,
    clearing: bool,
    cause: u8,
}
const T303_SLOTS: i32 = (60 * 12_000 + 169) / 170;
const T308_SLOTS: i32 = 10 * 12_000 / 170;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallRoute {
    pub main_address: TetraAddress,
    pub handle: u32,
    pub endpoint_id: u32,
    pub link_id: u32,
}

#[derive(Clone, Debug)]
pub struct CmceCall {
    pub protocol: CallState,
    pub basic_service: BasicService,
    pub route: CallRoute,
    transfer_token: u32,
}
impl core::ops::Deref for CmceCall {
    type Target = CallState;
    fn deref(&self) -> &Self::Target {
        &self.protocol
    }
}
impl core::ops::DerefMut for CmceCall {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.protocol
    }
}
impl CmceCall {
    pub fn create(
        id: u16,
        state: MsCcState,
        basic: BasicService,
        duplex: bool,
        route: CallRoute,
        allowed: bool,
    ) -> Result<Self, CmceError> {
        basic.write(&mut PackedBits::new())?;
        Ok(Self {
            protocol: CallState::new(id, state, kind_from_communication(basic.communication)?, duplex, allowed, 0)?,
            basic_service: basic,
            route,
            transfer_token: 0,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum NoticeKind {
    Setup,
    Proceed,
    Alert,
    SetupConfirm,
    CompleteConfirm,
    TxConfirm,
    TxGranted,
    TxCeased,
    TxWait,
    TxContinue,
    TxInterrupt,
    ReleaseIndication,
    ReleaseConfirm,
    Info,
}

#[derive(Clone, Debug)]
pub struct CmceNotice {
    pub route: CallRoute,
    pub kind: NoticeKind,
    pub id: u16,
    pub fields: Downlink,
    pub sdu: PackedBits,
    pub basic: BasicService,
    pub timeout: u8,
    pub grant: u8,
    pub speaker: Option<u32>,
    pub called_party: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechRoute {
    pub id: u16,
    pub sequence: u32,
    pub speaker: Option<u32>,
}

#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)] // Bounded inline wire payloads, never Box/alloc.
pub enum CmceAction {
    TrackOriginationTransfer(OriginationTransfer),
    UplinkSuppressed {
        route: CallRoute,
    },
    Uplink {
        sdu: PackedBits,
        route: CallRoute,
        stealing: bool,
        repeats: bool,
    },
    Configure {
        id: u16,
        route: CallRoute,
        basic: BasicService,
        state: MsUPlaneState,
    },
    Notify(CmceNotice),
    Speech(SpeechRoute),
    Call {
        change: CallChange,
        id: u16,
        new_id: u16,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CallChange {
    Created,
    Rekeyed,
    Removed,
}

#[derive(Clone, Copy, Debug)]
pub enum CmceEvent<'a> {
    Identity(Option<u32>),
    Downlink {
        sdu: BitView<'a>,
        route: CallRoute,
    },
    Originate {
        called: TetraAddress,
        basic: BasicService,
        duplex: bool,
        request_tx: bool,
        hook: bool,
        external: Option<BitView<'a>>,
    },
    Alert {
        id: u16,
        basic: Option<BasicService>,
        duplex: bool,
    },
    Connect {
        id: u16,
        basic: BasicService,
        duplex: bool,
    },
    Answer {
        id: u16,
        basic: Option<BasicService>,
        duplex: bool,
        complete: bool,
    },
    Demand {
        id: u16,
        priority: u8,
    },
    Cease {
        id: u16,
    },
    Disconnect {
        id: u16,
        cause: u8,
    },
    Release {
        id: u16,
        cause: u8,
    },
    Restore {
        id: u16,
    },
    Dtmf {
        id: u16,
        data: BitView<'a>,
    },
    Traffic {
        owner: Option<u32>,
    },
    Tick,
    Break,
    Reopen,
    Transmitted {
        id: u16,
    },
    OriginationFailed {
        transfer: OriginationTransfer,
        cause: u8,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CmceStatus {
    pub own_issi: Option<u32>,
    pub calls: u16,
    pub originations: u16,
    pub queued_actions: u16,
}

/// Inline CMCE storage. Drain actions before retrying an `OutputFull` event.
///
/// Capacities must be nonzero and fit `u16`; the action queue must hold a
/// complete downlink burst (four actions) and a two-action reopen burst for every call.
/// Timer expiries are processed one call per event to retain those small bounds.
///
/// Invalid capacities are rejected when constructing or initializing storage:
/// ```compile_fail
/// use tetra_ms_core::cmce::CmceEngine;
/// let _ = CmceEngine::<0, 2, 4>::new();
/// ```
/// ```compile_fail
/// use tetra_ms_core::cmce::CmceEngine;
/// let _ = CmceEngine::<2, 0, 4>::new();
/// ```
/// ```compile_fail
/// use tetra_ms_core::cmce::CmceEngine;
/// let _ = CmceEngine::<3, 2, 4>::new();
/// ```
/// ```compile_fail
/// use tetra_ms_core::cmce::CmceEngine;
/// let mut storage = core::mem::MaybeUninit::<CmceEngine<1, 1, 3>>::uninit();
/// CmceEngine::init_in_place(&mut storage);
/// ```
pub struct CmceEngine<const CALLS: usize, const ORIGINATIONS: usize, const ACTIONS: usize> {
    admission: AdmissionMode,
    pub own_issi: Option<u32>,
    pub dltime: TdmaTime,
    pub calls: CallTable<CmceCall, CALLS>,
    pub pending_originations: PendingStack<PendingOrigination<BasicService>, ORIGINATIONS>,
    pending_setup: Option<PendingSetup>,
    next_origination: u32,
    actions: Queue<CmceAction, ACTIONS>,
}
/// Hosted CMCE storage with one unidentified setup and the original call/action bounds.
pub type CmceCore = CmceEngine<MAX_CALLS, 1, MAX_ACTIONS>;

const _: () = {
    assert!(!core::mem::needs_drop::<CmceCore>());
    assert!(!core::mem::needs_drop::<CmceCall>());
};
impl<const CALLS: usize, const ORIGINATIONS: usize, const ACTIONS: usize> Default for CmceEngine<CALLS, ORIGINATIONS, ACTIONS> {
    fn default() -> Self {
        Self::new()
    }
}
impl<const CALLS: usize, const ORIGINATIONS: usize, const ACTIONS: usize> CmceEngine<CALLS, ORIGINATIONS, ACTIONS> {
    const VALID_CAPACITIES: () = {
        assert!(CALLS > 0 && CALLS <= u16::MAX as usize);
        assert!(ORIGINATIONS > 0 && ORIGINATIONS <= u16::MAX as usize);
        assert!(ACTIONS >= 4 && ACTIONS <= u16::MAX as usize);
        assert!(ACTIONS >= 2 * CALLS);
    };

    pub const STORAGE_BYTES: usize = core::mem::size_of::<Self>();
    pub const CALL_STORAGE_BYTES: usize = core::mem::size_of::<CallTable<CmceCall, CALLS>>();
    pub const ORIGINATION_STORAGE_BYTES: usize = core::mem::size_of::<PendingStack<PendingOrigination<BasicService>, ORIGINATIONS>>();
    pub const ACTION_STORAGE_BYTES: usize = core::mem::size_of::<Queue<CmceAction, ACTIONS>>();

    /// Initialize caller-owned storage without a complete temporary call entity.
    pub fn init_in_place(storage: &mut core::mem::MaybeUninit<Self>) -> &mut Self {
        // SAFETY: MaybeUninit grants exclusive, aligned, sufficiently sized
        // storage; init_at initializes every field before the reference escapes.
        unsafe {
            Self::init_at(storage.as_mut_ptr());
            storage.assume_init_mut()
        }
    }

    /// Initialize caller-owned storage without a complete entity-sized temporary.
    ///
    /// # Safety
    /// `out` must be aligned, writable, exclusively owned storage for `Self`.
    /// This initializes uninitialized storage; no previous value is dropped.
    pub unsafe fn init_at(out: *mut Self) {
        let () = Self::VALID_CAPACITIES;
        // SAFETY: the caller supplies the complete entity; all fields are written.
        unsafe {
            core::ptr::addr_of_mut!((*out).own_issi).write(None);
            core::ptr::addr_of_mut!((*out).admission).write(AdmissionMode::Active);
            core::ptr::addr_of_mut!((*out).dltime).write(TdmaTime::default());
            CallTable::init_at(core::ptr::addr_of_mut!((*out).calls));
            PendingStack::init_at(core::ptr::addr_of_mut!((*out).pending_originations));
            core::ptr::addr_of_mut!((*out).pending_setup).write(None);
            core::ptr::addr_of_mut!((*out).next_origination).write(0);
            Queue::init_at(core::ptr::addr_of_mut!((*out).actions));
        }
    }
    pub fn new() -> Self {
        let () = Self::VALID_CAPACITIES;
        Self {
            own_issi: None,
            admission: AdmissionMode::Active,
            dltime: TdmaTime::default(),
            calls: CallTable::new(),
            pending_originations: PendingStack::new(),
            pending_setup: None,
            next_origination: 0,
            actions: Queue::new(),
        }
    }
    pub fn status(&self) -> CmceStatus {
        CmceStatus {
            own_issi: self.own_issi,
            calls: self.calls.len() as u16,
            originations: self.pending_originations.len() as u16,
            queued_actions: self.actions.len(),
        }
    }
    /// Clear identity, calls, pending originations, time and queued actions.
    pub fn reset(&mut self) {
        const {
            assert!(!core::mem::needs_drop::<Self>());
        }
        let admission = self.admission;
        let next_origination = self.next_origination;
        // SAFETY: exclusive initialized storage has no Drop resources.
        unsafe {
            Self::init_at(core::ptr::from_mut(self));
        }
        self.admission = admission;
        self.next_origination = next_origination;
    }
    pub fn pop_action(&mut self) -> Option<CmceAction> {
        self.actions.pop()
    }
    pub fn admission_mode(&self) -> AdmissionMode {
        self.admission
    }
    pub fn set_admission_mode(&mut self, mode: AdmissionMode) -> Result<(), AdmissionError> {
        if self.actions.len() != 0 || !self.calls.is_empty() || !self.pending_originations.is_empty() {
            return Err(AdmissionError::Busy);
        }
        self.admission = mode;
        Ok(())
    }
    fn reserve(&self, count: usize) -> Result<(), CmceError> {
        if usize::from(self.actions.free()) < count {
            Err(CmceError::OutputFull)
        } else {
            Ok(())
        }
    }
    fn uplink(&mut self, sdu: PackedBits, route: CallRoute, stealing: bool) {
        self.uplink_with_origination(sdu, route, stealing, None);
    }
    fn uplink_with_origination(&mut self, sdu: PackedBits, mut route: CallRoute, stealing: bool, origination: Option<OriginationTransfer>) {
        route.main_address = signalling_address(route.main_address, self.own_issi);
        if self.admission == AdmissionMode::ReceiveOnly {
            self.actions.push(CmceAction::UplinkSuppressed { route });
            return;
        }
        if let Some(transfer) = origination {
            self.actions.push(CmceAction::TrackOriginationTransfer(transfer));
        }
        self.actions.push(CmceAction::Uplink {
            sdu,
            route,
            stealing,
            repeats: stealing,
        });
    }

    pub fn origination_transfer(&self) -> Option<OriginationTransfer> {
        self.pending_setup.map(|pending| OriginationTransfer {
            token: pending.token,
            disconnect: pending.clearing,
        })
    }

    pub fn transfer_is_current(&self, transfer: OriginationTransfer) -> bool {
        self.origination_transfer() == Some(transfer)
            || transfer.disconnect
                && self
                    .calls
                    .values()
                    .any(|call| call.transfer_token == transfer.token && call.locally_clearing())
    }

    pub fn abandon_origination(&mut self) -> Result<(), CmceError> {
        self.reserve(1)?;
        if self.pending_setup.is_some() {
            self.finish_pending(NoticeKind::ReleaseIndication, 1);
        }
        Ok(())
    }

    fn pending_notice(&mut self, kind: NoticeKind, cause: u8) {
        if let (Some(pending), Some(setup)) = (self.pending_originations.iter().last(), self.pending_setup) {
            self.actions.push(CmceAction::Notify(CmceNotice {
                route: CallRoute {
                    main_address: TetraAddress::new(setup.own, SsiType::Issi),
                    handle: 0,
                    endpoint_id: 0,
                    link_id: 0,
                },
                kind,
                id: 0,
                fields: Downlink {
                    kind: 6,
                    cause,
                    ..Default::default()
                },
                sdu: PackedBits::new(),
                basic: pending.basic_service,
                timeout: 0,
                grant: 0,
                speaker: None,
                called_party: pending.called_party.ssi,
            }));
        }
    }

    fn finish_pending(&mut self, kind: NoticeKind, cause: u8) {
        self.pending_notice(kind, cause);
        self.pending_originations = PendingStack::new();
        self.pending_setup = None;
    }

    fn disconnect_pending(&mut self, cause: u8, indication: bool) -> Result<(), CmceError> {
        let pending = self.pending_setup.ok_or(CmceError::UnknownCall)?;
        if pending.clearing {
            return Err(CmceError::NotAllowed);
        }
        let sdu = encode_uplink(Uplink::Disconnect { id: 0, cause })?;
        self.pending_setup = Some(PendingSetup {
            clearing: true,
            deadline: self.dltime.add_timeslots(T308_SLOTS),
            cause,
            ..pending
        });
        if indication {
            self.pending_notice(NoticeKind::ReleaseIndication, cause);
        }
        self.uplink_with_origination(
            sdu,
            CallRoute {
                main_address: TetraAddress::new(pending.own, SsiType::Issi),
                handle: 0,
                endpoint_id: 0,
                link_id: 0,
            },
            false,
            self.origination_transfer(),
        );
        Ok(())
    }
    /// Commit this call's requested state and emit the shared U-plane state.
    /// A degrant/teardown may emit another still-active call's configuration.
    pub fn configure(&mut self, id: u16, mut state: MsUPlaneState) -> Result<(), CmceError> {
        if self.admission == AdmissionMode::ReceiveOnly {
            state.tx_grant = false;
        }
        let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
        // Listening priority must not discard a valid local floor grant.
        if state.switch_u_plane
            && !state.tx_grant
            && call.last_uplane.is_none_or(|previous| !previous.switch_u_plane)
            && self.calls.values().any(|other| other.blocks_uplane_of(id, call.kind))
        {
            return Ok(());
        }
        self.reserve(1)?;
        let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
        call.configure(state);
        let own = (id, call.route, call.basic_service, state);
        // MLE/MAC share one U-plane configuration. Clearing/degranting one call
        // must retain another live floor, or its listening state, rather than
        // switching that unrelated call off.
        let effective = self
            .calls
            .values()
            .filter_map(|other| {
                let active = other.last_uplane.filter(|u| u.switch_u_plane)?;
                (other.call_identifier != id && !state.tx_grant && (active.tx_grant || !state.switch_u_plane)).then_some((other, active))
            })
            .max_by_key(|(other, active)| (active.tx_grant, other.kind == MsCallKind::Individual))
            .map(|(other, active)| (other.call_identifier, other.route, other.basic_service, active))
            .unwrap_or(own);
        self.actions.push(CmceAction::Configure {
            id: effective.0,
            route: effective.1,
            basic: effective.2,
            state: effective.3,
        });
        Ok(())
    }
    pub fn apply_grant(&mut self, id: u16, grant: u8, speaker: Option<u32>) -> Result<(), CmceError> {
        self.reserve(1)?;
        let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
        if call.locally_clearing() {
            return Err(CmceError::NotAllowed);
        }
        if let Some(state) = call.protocol.apply_grant(self.own_issi, grant, speaker)? {
            self.configure(id, state)?;
        } else {
            self.revoke_stale_tx(id)?;
        }
        Ok(())
    }
    fn revoke_stale_tx(&mut self, id: u16) -> Result<(), CmceError> {
        let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
        if call.tx_grant_state != MsTxGrantState::GrantedSelf
            && let Some(previous) = call.last_uplane.filter(|state| state.tx_grant)
        {
            self.configure(
                id,
                MsUPlaneState {
                    tx_grant: false,
                    ..previous
                },
            )?;
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn notify(&mut self, kind: NoticeKind, id: u16, fields: Downlink, sdu: &PackedBits, grant: u8, speaker: Option<u32>, route: CallRoute) {
        let basic = self.calls.get(&id).map_or(DEFAULT_BASIC, |call| call.basic_service);
        let timeout = self.calls.get(&id).map_or(0, |call| call.timers.call_timeout);
        let called_party = self.calls.get(&id).map_or(0, |call| call.route.main_address.ssi);
        self.actions.push(CmceAction::Notify(CmceNotice {
            route,
            kind,
            id,
            fields,
            sdu: sdu.clone(),
            basic,
            timeout,
            grant,
            speaker,
            called_party,
        }));
    }
    fn floor_route(&self, id: u16) -> Result<(CallRoute, bool), CmceError> {
        let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
        let (main_address, link_id, stealing) =
            super::floor_route(call.route.main_address, self.own_issi, call.route.link_id, call.last_uplane);
        Ok((
            CallRoute {
                main_address,
                link_id,
                ..call.route
            },
            stealing,
        ))
    }
    /// Errors never consume an event or mutate protocol state. Conservative
    /// output reservation makes retrying after draining actions deterministic.
    pub fn push_event(&mut self, now: TdmaTime, event: CmceEvent<'_>) -> Result<(), CmceError> {
        if self.admission == AdmissionMode::ReceiveOnly
            && !matches!(
                event,
                CmceEvent::Identity(_)
                    | CmceEvent::Downlink { .. }
                    | CmceEvent::Traffic { .. }
                    | CmceEvent::Tick
                    | CmceEvent::Break
                    | CmceEvent::Reopen
            )
        {
            return Err(CmceError::ReceiveOnly);
        }
        let count = match event {
            CmceEvent::Tick => {
                if self.pending_setup.is_some_and(|pending| now.diff(pending.deadline) >= 0) {
                    if self.pending_setup.is_some_and(|pending| pending.clearing) {
                        1
                    } else {
                        3
                    }
                } else {
                    self.calls
                        .values()
                        .find(|call| call.timer_expiry_cause(now).is_some())
                        .map_or(0, |call| if call.locally_clearing() { 3 } else { 4 })
                }
            }
            CmceEvent::Break => self.calls.len() + usize::from(self.pending_setup.is_some()),
            CmceEvent::Reopen => 2 * self.calls.len() + usize::from(self.pending_setup.is_some()),
            CmceEvent::Downlink { .. } => 4,
            CmceEvent::Disconnect { id: 0, .. } | CmceEvent::Release { id: 0, .. } => 2,
            CmceEvent::Disconnect { .. } | CmceEvent::Release { .. } => 3,
            CmceEvent::OriginationFailed { .. } => 3,
            _ => 2,
        };
        self.reserve(count)?;
        let old_time = self.dltime;
        self.dltime = now;
        let result = self.dispatch(event);
        if result.is_err() {
            self.dltime = old_time;
        }
        result
    }
    fn dispatch(&mut self, event: CmceEvent<'_>) -> Result<(), CmceError> {
        match event {
            CmceEvent::Identity(own) => {
                if own.is_some_and(|ssi| ssi == 0 || ssi > 0xff_ffff) {
                    return Err(CmceError::InvalidValue);
                }
                self.own_issi = own;
            }
            CmceEvent::Downlink { sdu, route } => {
                let fields = downlink::decode(sdu)?;
                let sdu = PackedBits::from_view(sdu)?;
                self.downlink(fields, &sdu, route)?;
            }
            CmceEvent::Originate {
                called,
                basic,
                duplex,
                request_tx,
                hook,
                external,
            } => {
                let own = self.own_issi.ok_or(CmceError::NotAllowed)?;
                if own == 0 || own > 0xff_ffff {
                    return Err(CmceError::InvalidValue);
                }
                if !self.pending_originations.is_empty() {
                    return Err(CmceError::NotAllowed);
                }
                let token = self.next_origination.checked_add(1).ok_or(CmceError::Capacity)?;
                let sdu = encode_uplink(Uplink::Setup {
                    called: called.ssi,
                    basic,
                    hook,
                    duplex,
                    request_tx,
                    external,
                })?;
                self.pending_originations.push(PendingOrigination {
                    called_party: called,
                    basic_service: basic,
                    simplex_duplex_selection: duplex,
                })?;
                self.next_origination = token;
                self.pending_setup = Some(PendingSetup {
                    token,
                    own,
                    deadline: self.dltime.add_timeslots(T303_SLOTS),
                    clearing: false,
                    cause: 0,
                });
                self.uplink_with_origination(
                    sdu,
                    CallRoute {
                        main_address: TetraAddress::new(own, SsiType::Issi),
                        handle: 0,
                        endpoint_id: 0,
                        link_id: 0,
                    },
                    false,
                    self.origination_transfer(),
                );
            }
            CmceEvent::Alert { id, basic, duplex } => self.answer(id, basic, duplex, true)?,
            CmceEvent::Connect { id, basic, duplex } => self.answer(id, Some(basic), duplex, false)?,
            CmceEvent::Answer {
                id,
                basic,
                duplex,
                complete,
            } => {
                let alert = !complete && self.calls.get(&id).ok_or(CmceError::UnknownCall)?.needs_alert();
                self.answer(id, basic, duplex, alert)?;
            }
            CmceEvent::Demand { id, priority } => {
                let (route, stealing) = self.floor_route(id)?;
                let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
                let sdu = encode_uplink(Uplink::TxDemand {
                    id,
                    priority,
                    encrypted: call.basic_service.encrypted,
                })?;
                call.request_tx(priority)?;
                self.uplink(sdu, route, stealing);
            }
            CmceEvent::Cease { id } => {
                let (route, stealing) = self.floor_route(id)?;
                let sdu = encode_uplink(Uplink::TxCeased { id })?;
                let state = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?.cease(None);
                self.uplink(sdu, route, stealing);
                self.configure(id, state)?;
            }
            CmceEvent::Disconnect { id, cause } => self.clear(id, cause, false)?,
            CmceEvent::Release { id, cause } => self.clear(id, cause, true)?,
            CmceEvent::Restore { id } => {
                let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
                let sdu = encode_uplink(Uplink::Restore {
                    id,
                    other_party: call.route.main_address.ssi,
                    request_tx: call.restoration_requests_tx(),
                    basic: call.basic_service,
                })?;
                self.uplink(sdu, call.route, false);
            }
            CmceEvent::Dtmf { id, data } => {
                let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
                if !call.allows_dtmf() {
                    return Err(CmceError::NotAllowed);
                }
                let decoded = decode_dtmf(data)?;
                if decoded.kind > 1 {
                    return Err(CmceError::NotAllowed);
                }
                let sdu = encode_uplink(Uplink::Info { id, dtmf: data })?;
                let (route, stealing) = self.floor_route(id)?;
                self.uplink(sdu, route, stealing);
            }
            CmceEvent::Traffic { owner } => {
                if let Some(speech) = self.receive_traffic(owner) {
                    self.actions.push(CmceAction::Speech(speech));
                }
            }
            CmceEvent::Transmitted { id } => {
                self.transmitted(id)?;
            }
            CmceEvent::Tick => {
                if let Some(pending) = self.pending_setup
                    && self.dltime.diff(pending.deadline) >= 0
                {
                    if pending.clearing {
                        self.finish_pending(NoticeKind::ReleaseConfirm, pending.cause);
                    } else {
                        self.disconnect_pending(13, true)?;
                    }
                    return Ok(());
                }
                let expired = self.calls.iter().find_map(|(id, call)| {
                    call.timer_expiry_cause(self.dltime)
                        .map(|cause| (*id, cause, call.locally_clearing()))
                });
                if let Some((id, cause, clearing)) = expired {
                    if clearing {
                        let cause = self.calls.get(&id).and_then(|call| call.disconnect_cause).unwrap_or(cause);
                        self.finish_call(id, NoticeKind::ReleaseConfirm, cause)?;
                    } else {
                        self.clear(id, cause, false)?;
                        self.local_notice(id, NoticeKind::ReleaseIndication, cause)?;
                    }
                }
            }
            CmceEvent::Break | CmceEvent::Reopen => {
                if let Some(pending) = self.pending_setup {
                    self.finish_pending(
                        if pending.clearing {
                            NoticeKind::ReleaseConfirm
                        } else {
                            NoticeKind::ReleaseIndication
                        },
                        8,
                    );
                }
                let reopen = matches!(event, CmceEvent::Reopen);
                let mut ids = [None; CALLS];
                for (slot, id) in ids.iter_mut().zip(self.calls.keys()) {
                    *slot = Some(*id);
                }
                for id in ids.into_iter().flatten() {
                    let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
                    let state = if reopen { call.clear(true, 19) } else { call.broken() };
                    self.configure(id, state)?;
                    if reopen {
                        self.calls.remove(&id);
                        self.actions.push(CmceAction::Call {
                            change: CallChange::Removed,
                            id,
                            new_id: 0,
                        });
                    }
                }
            }
            CmceEvent::OriginationFailed { transfer, cause } => {
                if cause > 23 {
                    return Err(CmceError::InvalidValue);
                }
                if self.origination_transfer() == Some(transfer) {
                    self.finish_pending(
                        if transfer.disconnect {
                            NoticeKind::ReleaseConfirm
                        } else {
                            NoticeKind::ReleaseIndication
                        },
                        cause,
                    );
                } else if transfer.disconnect {
                    let id = self
                        .calls
                        .iter()
                        .find_map(|(id, call)| (call.transfer_token == transfer.token && call.locally_clearing()).then_some(*id));
                    if let Some(id) = id {
                        self.finish_call(id, NoticeKind::ReleaseConfirm, cause)?;
                    }
                }
            }
        }
        Ok(())
    }
    fn answer(&mut self, id: u16, basic: Option<BasicService>, duplex: bool, alert: bool) -> Result<(), CmceError> {
        let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
        let basic = basic.unwrap_or(call.basic_service);
        let sdu = encode_uplink(if alert {
            Uplink::Alert { id, duplex, basic }
        } else {
            Uplink::Connect {
                id,
                hook: call.hook_on_off,
                duplex,
                basic,
            }
        })?;
        let route = call.route;
        if !alert {
            let timeout = call.timers.setup_timeout.unwrap_or(0);
            self.calls
                .get_mut(&id)
                .ok_or(CmceError::UnknownCall)?
                .start_setup_timer(self.dltime, timeout, timeout)?;
        }
        self.uplink(sdu, route, false);
        Ok(())
    }
    fn clear(&mut self, id: u16, cause: u8, release: bool) -> Result<(), CmceError> {
        if cause > 23 {
            return Err(CmceError::InvalidValue);
        }
        if id == 0 && self.pending_setup.is_some() {
            return self.disconnect_pending(cause, false);
        }
        let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
        if call.locally_clearing() {
            return Err(CmceError::NotAllowed);
        }
        if release && call.kind != MsCallKind::Individual {
            return self.finish_call(id, NoticeKind::ReleaseConfirm, cause);
        }
        let token = self.next_origination.checked_add(1).ok_or(CmceError::Capacity)?;
        let sdu = encode_uplink(if release {
            Uplink::Release { id, cause }
        } else {
            Uplink::Disconnect { id, cause }
        })?;
        let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
        let state = call.clear(release, cause);
        call.tx_grant_state = MsTxGrantState::None;
        call.pending_tx_request = false;
        call.timers.setup_phase_deadline = Some(self.dltime.add_timeslots(T308_SLOTS));
        call.timers.call_deadline = None;
        call.transfer_token = token;
        self.next_origination = token;
        let route = call.route;
        self.uplink_with_origination(sdu, route, false, Some(OriginationTransfer { token, disconnect: true }));
        self.configure(id, state)?;
        Ok(())
    }

    fn local_notice(&mut self, id: u16, kind: NoticeKind, cause: u8) -> Result<(), CmceError> {
        let call = self.calls.get(&id).ok_or(CmceError::UnknownCall)?;
        self.notify(
            kind,
            id,
            Downlink {
                kind: 6,
                cause,
                ..Default::default()
            },
            &PackedBits::new(),
            0,
            None,
            call.route,
        );
        Ok(())
    }

    fn finish_call(&mut self, id: u16, kind: NoticeKind, cause: u8) -> Result<(), CmceError> {
        self.local_notice(id, kind, cause)?;
        let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
        let state = call.clear(true, cause);
        call.tx_grant_state = MsTxGrantState::None;
        call.pending_tx_request = false;
        self.configure(id, state)?;
        self.calls.remove(&id);
        self.actions.push(CmceAction::Call {
            change: CallChange::Removed,
            id,
            new_id: 0,
        });
        Ok(())
    }
    fn downlink(&mut self, p: Downlink, sdu: &PackedBits, route: CallRoute) -> Result<(), CmceError> {
        let id = p.id;
        if matches!(p.kind, 4 | 6) && p.cause > 23 {
            return Err(CmceError::InvalidValue);
        }
        if !matches!(p.kind, 4 | 6) && self.calls.get(&id).is_some_and(|call| call.locally_clearing()) {
            return Err(CmceError::NotAllowed);
        }
        if id == 0 && matches!(p.kind, 4 | 6) && self.pending_setup.is_some() {
            if p.cause > 23 {
                return Err(CmceError::InvalidValue);
            }
            let clearing = self.pending_setup.is_some_and(|pending| pending.clearing);
            if p.kind == 4 {
                self.uplink(encode_uplink(Uplink::Release { id: 0, cause: p.cause })?, route, false);
            }
            self.finish_pending(
                if clearing && p.kind == 6 {
                    NoticeKind::ReleaseConfirm
                } else {
                    NoticeKind::ReleaseIndication
                },
                p.cause,
            );
            return Ok(());
        }
        if matches!(p.kind, 2 | 3 | 7 | 11 | 13 | 14) {
            resolve_floor_grant(self.own_issi, p.grant, p.speaker)?;
        }
        if let Some(new_id) = p.new_id
            && new_id != id
            && self.calls.contains_key(&id)
            && self.calls.contains_key(&new_id)
        {
            // The public table's remap helper permits replacement; a network
            // reassignment must not silently evict a concurrently tracked call.
            return Err(CmceError::Capacity);
        }
        match p.kind {
            7 => {
                let basic = p.basic.ok_or(CmceError::InvalidValue)?;
                let kind = kind_from_communication(basic.communication)?;
                if ignore_group_setup(kind, self.own_issi, p.speaker) {
                    return Ok(());
                }
                if kind != MsCallKind::Individual && self.calls.contains_key(&id) {
                    let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
                    let previous = call.current_speaker_ssi;
                    call.route = route;
                    if !call.group_rebroadcast(p.permission_denied) {
                        return Ok(());
                    }
                    self.apply_grant(id, p.grant, p.speaker)?;
                    let speaker = self.calls.get(&id).and_then(|call| call.current_speaker_ssi);
                    if speaker != previous {
                        self.notify(
                            NoticeKind::TxGranted,
                            id,
                            Downlink { extension: None, ..p },
                            sdu,
                            resolve_floor_grant(self.own_issi, p.grant, p.speaker)?,
                            speaker,
                            route,
                        );
                    }
                    return Ok(());
                }
                let mut call = CmceCall::create(id, MsCcState::MtCallSetup, basic, p.duplex, route, !p.permission_denied)?;
                let timeout = p.timeout.unwrap_or(0);
                call.incoming(p.speaker, p.hook, self.dltime, timeout, timeout)?;
                self.calls.insert(id, call)?;
                self.actions.push(CmceAction::Call {
                    change: CallChange::Created,
                    id,
                    new_id: 0,
                });
                self.notify(NoticeKind::Setup, id, p, sdu, p.grant, p.speaker, route);
                if kind != MsCallKind::Individual {
                    let grant = resolve_floor_grant(self.own_issi, p.grant, p.speaker)?;
                    self.apply_grant(id, p.grant, p.speaker)?;
                    if grant == 0 || grant == 3 {
                        self.notify(NoticeKind::TxGranted, id, p, sdu, grant, p.speaker, route);
                    }
                }
            }
            0..=2 => {
                if self.calls.is_full() && !self.calls.contains_key(&id) {
                    return Err(CmceError::Capacity);
                }
                if !self.calls.contains_key(&id) {
                    if self.pending_setup.is_none_or(|pending| pending.clearing) {
                        return Err(CmceError::UnknownCall);
                    }
                    let pending = self.pending_originations.iter().last();
                    let (basic, duplex) = originating_service(p.basic, pending, p.duplex, DEFAULT_BASIC);
                    self.calls.insert(
                        id,
                        CmceCall::create(
                            id,
                            MsCcState::MoCallSetup,
                            basic,
                            duplex,
                            route,
                            if p.kind == 1 { true } else { !p.permission_denied },
                        )?,
                    )?;
                    self.pending_originations.pop();
                    self.pending_setup = None;
                    self.actions.push(CmceAction::Call {
                        change: CallChange::Created,
                        id,
                        new_id: 0,
                    });
                }
                let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
                call.route = route;
                if p.kind == 0 {
                    if let Some(basic) = p.basic {
                        call.basic_service = basic;
                    }
                    let timeout = p.setup_timeout.unwrap_or(0);
                    call.start_setup_timer(self.dltime, timeout, timeout)?;
                    self.notify(NoticeKind::Alert, id, p, sdu, p.grant, None, route);
                } else if p.kind == 1 {
                    let timeout = p.setup_timeout.unwrap_or(0);
                    call.proceed(self.dltime, timeout, timeout)?;
                    self.notify(NoticeKind::Proceed, id, p, sdu, p.grant, None, route);
                } else {
                    let timeout = p.timeout.unwrap_or(0);
                    call.connect(self.dltime, timeout, timeout, p.permission_denied, Some(p.duplex))?;
                    self.apply_grant(id, p.grant, None)?;
                    self.notify(NoticeKind::SetupConfirm, id, p, sdu, p.grant, None, route);
                }
            }
            3 => {
                if let Some(call) = self.calls.get_mut(&id) {
                    call.route = route;
                    let timeout = p.timeout.unwrap_or(0);
                    call.connect(self.dltime, timeout, timeout, p.permission_denied, None)?;
                    self.apply_grant(id, p.grant, None)?;
                    self.notify(NoticeKind::CompleteConfirm, id, p, sdu, p.grant, None, route);
                }
            }
            11 => {
                if let Some(call) = self.calls.get_mut(&id) {
                    call.route = route;
                    let outcome = call.granted_event(self.own_issi, p.grant, p.speaker, p.permission_denied)?;
                    if outcome.ignored {
                        return Ok(());
                    }
                    if let Some(state) = outcome.configure {
                        self.configure(id, state)?;
                    } else {
                        self.revoke_stale_tx(id)?;
                    }
                    let speaker = p.speaker.or_else(|| self.calls.get(&id).and_then(|call| call.current_speaker_ssi));
                    self.notify(
                        if outcome.confirm_request {
                            NoticeKind::TxConfirm
                        } else {
                            NoticeKind::TxGranted
                        },
                        id,
                        p,
                        sdu,
                        outcome.grant,
                        speaker,
                        route,
                    );
                }
            }
            9 | 10 | 12 | 13 => {
                if let Some(call) = self.calls.get_mut(&id) {
                    call.route = route;
                    let state = match p.kind {
                        9 => Some(call.cease(Some(p.permission_denied))),
                        10 => call.continue_tx(p.permission_denied, p.resume),
                        12 => Some(call.wait(p.permission_denied)),
                        _ => call.interrupted_event(self.own_issi, p.grant, p.speaker, p.permission_denied)?,
                    };
                    if let Some(state) = state {
                        self.configure(id, state)?;
                    }
                }
                let kind = match p.kind {
                    9 => NoticeKind::TxCeased,
                    10 => NoticeKind::TxContinue,
                    12 => NoticeKind::TxWait,
                    _ => NoticeKind::TxInterrupt,
                };
                self.notify(kind, id, p, sdu, p.grant, p.speaker, route);
            }
            4 => {
                self.notify(NoticeKind::ReleaseIndication, id, p, sdu, p.grant, None, route);
                if let Some(call) = self.calls.get_mut(&id) {
                    call.route = route;
                    let state = call.clear(true, p.cause);
                    self.uplink(encode_uplink(Uplink::Release { id, cause: p.cause })?, route, false);
                    self.configure(id, state)?;
                    self.calls.remove(&id);
                    self.actions.push(CmceAction::Call {
                        change: CallChange::Removed,
                        id,
                        new_id: 0,
                    });
                }
            }
            6 => {
                let local = self.calls.get(&id).is_some_and(|call| call.locally_clearing());
                if let Some(call) = self.calls.get_mut(&id) {
                    call.route = route;
                    let state = call.clear(true, p.cause);
                    self.configure(id, state)?;
                }
                self.notify(
                    if local {
                        NoticeKind::ReleaseConfirm
                    } else {
                        NoticeKind::ReleaseIndication
                    },
                    id,
                    p,
                    sdu,
                    p.grant,
                    None,
                    route,
                );
                self.calls.remove(&id);
                self.actions.push(CmceAction::Call {
                    change: CallChange::Removed,
                    id,
                    new_id: 0,
                });
            }
            5 | 14 => {
                let mut key = id;
                if p.kind == 5
                    && let Some(call) = self.calls.get_mut(&id)
                {
                    call.route = route;
                    call.info(self.dltime, p.setup_timeout.map(|v| (v, v)), p.timeout.map(|v| (v, v)), p.reset)?;
                }
                if let Some(new_id) = p.new_id
                    && self.calls.contains_key(&id)
                {
                    self.calls.remap(id, new_id)?;
                    if id != new_id {
                        self.actions.push(CmceAction::Call {
                            change: CallChange::Rekeyed,
                            id,
                            new_id,
                        });
                    }
                    key = new_id;
                    if let Some(call) = self.calls.get_mut(&key) {
                        call.call_identifier = key;
                    }
                }
                if p.kind == 5 {
                    // Unknown calls still deliver the original indication; only
                    // an actually tracked call can adopt a new identifier.
                    self.notify(NoticeKind::Info, key, p, sdu, p.grant, None, route);
                } else if let Some(call) = self.calls.get_mut(&key) {
                    call.route = route;
                    call.restore(self.dltime, p.timeout.map(|v| (v, v)), p.reset)?;
                    self.apply_grant(key, p.grant, None)?;
                }
            }
            _ => return Err(CmceError::Unsupported),
        }
        Ok(())
    }
    pub fn receive_traffic(&mut self, owner: Option<u32>) -> Option<SpeechRoute> {
        let mut target = owner.and_then(|owner| {
            self.calls
                .values()
                .find(|call| call.route.main_address.ssi == owner && call.last_uplane.is_some_and(|u| u.switch_u_plane))
                .map(|call| call.call_identifier)
        });
        if target.is_none() {
            let mut active = self
                .calls
                .values()
                .filter(|call| call.last_uplane.is_some_and(|u| u.switch_u_plane));
            if let (Some(call), None) = (active.next(), active.next()) {
                target = Some(call.call_identifier);
            }
        }
        let call = self.calls.get_mut(&target?)?;
        if !call.accepts_downlink() {
            return None;
        }
        call.rx_speech_frames = call.rx_speech_frames.saturating_add(1);
        Some(SpeechRoute {
            id: call.call_identifier,
            sequence: call.rx_speech_frames,
            speaker: call.current_speaker_ssi,
        })
    }
    pub fn transmit_target(&self) -> Option<u16> {
        if self.admission == AdmissionMode::ReceiveOnly {
            return None;
        }
        self.calls
            .values()
            .find(|call| call.accepts_uplink())
            .map(|call| call.call_identifier)
    }
    pub fn transmitted(&mut self, id: u16) -> Result<u32, CmceError> {
        if self.admission == AdmissionMode::ReceiveOnly {
            return Err(CmceError::ReceiveOnly);
        }
        let call = self.calls.get_mut(&id).ok_or(CmceError::UnknownCall)?;
        if !call.accepts_uplink() {
            return Err(CmceError::NotAllowed);
        }
        call.tx_speech_frames = call.tx_speech_frames.saturating_add(1);
        Ok(call.tx_speech_frames)
    }
}
