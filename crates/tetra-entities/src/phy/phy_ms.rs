use tetra_config::magentastation::SharedConfig;
use tetra_core::tetra_entities::TetraEntity;
use tetra_core::{BitBuffer, BurstType, PhyBlockNum, PhyBlockType, Sap, TdmaTime, TrainingSequence};
use tetra_ms_core::physical::FeedbackError;
use tetra_pdus::phy::traits::rxtx_dev::{RfPath, RxBurstBits, RxTxDev, TxBurstPlacement, TxSlotBits};
use tetra_saps::physical::{AttemptId, CompletionPolicy, Disposition, GenerationFeedback, PhysicalFeedback, TxAttempt};
use tetra_saps::tlmb::{TlmbMonitorInd, TlmbScanDwellInd};
use tetra_saps::tp::TpUnitdataInd;
use tetra_saps::{SapMsg, SapMsgInner};

use crate::phy::components::{burst_consts::*, slotter, train_consts::TIMESLOT_TYPE4_BITS};
use crate::{MessageQueue, TetraEntityTrait};

/// Consecutive demodulated downlink slots without a decodable burst
/// (training-sequence/AACH decode failure) after which the MS PHY declares a
/// serving-cell downlink failure to the MLE (ETSI TS 100 392-2 cl. 18.3.4.5.3).
///
/// Kept below the demodulator's own `slots_since_last_valid_burst >= 100`
/// revert-to-`DlUnsynchronized` threshold so that the failure is surfaced while
/// the demodulator is still producing (empty) slots — and the run loop is still
/// ticking — rather than after it has stopped, when no ticks would run.
const DOWNLINK_FAILURE_SLOTS: u32 = 50;

/// Cadence (in demodulated downlink slots) at which the MS PHY refreshes the
/// serving-cell RSSI to the MLE while camped, in addition to the transition
/// indications on sync/failure. One TDMA multiframe (18 slots, ~255 ms) gives a
/// smooth receive-level readout for the management UI and a reselection input
/// for the MLE (ETSI TS 100 392-2 cl. 18.3.4) without flooding the SAP with a
/// per-slot message.
const RSSI_REPORT_SLOTS: u32 = 18;

/// Consecutive **unsynchronized** `drive_rx` cycles (SDR read quanta with no
/// demodulated slot) after which the MS PHY emits a scan-dwell heartbeat
/// (`TlmbScanDwellInd`) to the MLE so the scanning cell-selection engine can
/// advance across a candidate carrier that carries no detectable downlink
/// (ETSI TS 100 392-2 cl. 18.3.4 initial cell selection).
///
/// **[impl policy]** — not an air-interface value. While unsynchronized the
/// demodulator never marks a slot available, so `drive_rx` returns `None` and
/// the run loop cannot advance a tick-based dwell; counting these sample-paced
/// cycles gives an approximate, time-proportional dwell instead. The codeplug
/// `dwell_ms` is therefore honoured only approximately; this count is the
/// hardware-tunable knob (raise for a longer dwell per empty carrier, lower for
/// a faster sweep).
const SCAN_DWELL_CYCLES: u32 = 200;

/// A fully-built uplink burst waiting to be transmitted in a specific slot.
///
/// Held between the `TpUnitdataReq` that produces it and the `drive_rx` call
/// whose device transaction actually schedules it onto the air. The bits are the
/// type-5 modulation bits of a Normal or Control Uplink Burst (SN1..SNmax); the
/// modulator places them within the slot per the burst delay (cl. 9.4.3.4).
struct PendingTx {
    /// Absolute TDMA time (demodulator-local basis) of the uplink slot the
    /// burst is scheduled in: the exact granted opportunity `dltime + 2`
    /// (cl. 9.3.9). Retirement compares against the TX generation frontier
    /// ([`RxTxDev::tx_air_time`]), which advances past this slot once the
    /// modulator has produced the burst.
    time: TdmaTime,
    /// Uplink burst modulation bits (NUB or CUB).
    burst: Vec<u8>,
    placement: TxBurstPlacement,
    attempt: Option<TxAttempt>,
    presented: bool,
}

/// MS-mode physical layer.
///
/// The MS PHY is **receive-driven**: it continuously demodulates the downlink, recovers
/// TDMA slot timing from the SYNC burst (ref. ETSI TS 100 392-2 clause 7),
/// and drives the stack clock from RX. It transmits only granted uplink bursts.
///
/// On every demodulated downlink slot the burst is split into its constituent
/// blocks (Clause 9.4.4.2.5/9.4.4.2.6) and
/// forwarded to [`crate::lmac::lmac_ms::LmacMs`] as `TpUnitdataInd`.
pub struct PhyMs<D: RxTxDev> {
    _config: SharedConfig,

    /// Downlink TDMA time, recovered from the received burst timing (a relative
    /// slot count until the BSCH content is decoded in a later phase).
    dltime: TdmaTime,

    /// Whether downlink frame synchronization has been achieved.
    synced: bool,

    /// Consecutive demodulated downlink slots with no decodable burst while
    /// synchronized. Drives the radio-link-failure declaration once it reaches
    /// [`DOWNLINK_FAILURE_SLOTS`] (cl. 18.3.4.5.3).
    slots_without_burst: u32,

    /// Decodable downlink slots since the last serving-cell RSSI refresh to the
    /// MLE. Throttles the periodic monitor indication to [`RSSI_REPORT_SLOTS`].
    slots_since_rssi_report: u32,

    /// Consecutive unsynchronized `drive_rx` cycles with no demodulated slot.
    /// Drives the scan-dwell heartbeat to the MLE once it reaches
    /// [`SCAN_DWELL_CYCLES`] so scanning advances across an empty candidate
    /// carrier (cl. 18.3.4). Reset on synchronization and after each heartbeat.
    unsynced_cycles: u32,

    /// Uplink burst awaiting transmission in a granted slot, if any. `None`
    /// means the TX stream stays idle (silence) this cycle — the MS only puts
    /// energy on air during a granted opportunity.
    pending_tx: Option<PendingTx>,

    /// Whether the antenna is currently switched to the TX path. Tracks the
    /// half-duplex changeover hook so it is only toggled on transitions (no-op
    /// on full-duplex hardware).
    tx_path_active: bool,

    /// Whether the uplink carrier has been derived from the serving cell's
    /// SYSINFO and applied to the SDR TX chain (`TpcTxTuneReq`, EN 300 392-2
    /// cl. 18.4.2.2). The TX chain starts on a provisional centre, so no uplink
    /// burst is transmitted until this is set — otherwise energy would be keyed
    /// on the wrong frequency.
    tx_frequency_set: bool,

    /// RX/TX device.
    rxtxdev: D,
}

impl<D: RxTxDev> PhyMs<D> {
    pub fn new(config: SharedConfig, rxtxdev: D) -> Self {
        Self {
            _config: config,
            dltime: TdmaTime::default(),
            synced: false,
            slots_without_burst: 0,
            slots_since_rssi_report: 0,
            unsynced_cycles: 0,
            pending_tx: None,
            tx_path_active: false,
            tx_frequency_set: false,
            rxtxdev,
        }
    }

    /// Notify the MLE of a serving-cell downlink monitoring transition.
    ///
    /// Emitted on a change of the downlink-available state (failure or recovery)
    /// and periodically to refresh the serving-cell RSSI while camped. Internal
    /// IPC only (not an air-interface PDU); the MLE maps the availability
    /// transitions onto the standardized MLE-BREAK / MLE-REOPEN primitives
    /// (cl. 18.3.4.5.3 / 18.3.4.7) and uses `rssi_dbfs` as a reselection input
    /// (cl. 18.3.4) / receive-level readout for the management UI.
    fn emit_monitor_ind(queue: &mut MessageQueue, downlink_available: bool, rssi_dbfs: Option<f32>) {
        queue.push_back(SapMsg {
            sap: Sap::TlmbSap,
            src: TetraEntity::Phy,
            dest: TetraEntity::Mle,
            msg: SapMsgInner::TlmbMonitorInd(TlmbMonitorInd {
                downlink_available,
                rssi_dbfs,
            }),
        });
    }

    /// Emit a scan-dwell heartbeat to the MLE (**[impl policy]**, cl. 18.3.4):
    /// the currently-tuned candidate carrier has yielded no downlink within the
    /// dwell window, so the scanning cell-selection engine should advance to the
    /// next candidate. Internal IPC only (not an air-interface PDU).
    fn emit_scan_dwell_ind(queue: &mut MessageQueue, rssi_dbfs: Option<f32>) {
        queue.push_back(SapMsg {
            sap: Sap::TlmbSap,
            src: TetraEntity::Phy,
            dest: TetraEntity::Mle,
            msg: SapMsgInner::TlmbScanDwellInd(TlmbScanDwellInd { rssi_dbfs }),
        });
    }

    /// Forward a single decoded downlink block to the LMAC over the TP SAP.
    fn send_rxblock_to_lmac(
        queue: &mut MessageQueue,
        train_type: TrainingSequence,
        burst_type: BurstType,
        block_type: PhyBlockType,
        block_num: PhyBlockNum,
        bits: BitBuffer,
        time: TdmaTime,
    ) {
        let sapmsg = SapMsg {
            sap: Sap::TpSap,
            src: TetraEntity::Phy,
            dest: TetraEntity::Lmac,
            msg: SapMsgInner::TpUnitdataInd(TpUnitdataInd {
                train_type,
                burst_type,
                block_type,
                block_num,
                block: bits,
                time,
            }),
        };
        queue.push_back(sapmsg);
    }

    /// Reassemble the 30-bit broadcast block (BBK, carrying the AACH) that a
    /// normal downlink burst carries in two segments either side of the
    /// training sequence (Clause 9.4.4.2.5).
    fn extract_ndb_bbk(bits: &[u8]) -> BitBuffer {
        let mut bbk = BitBuffer::new(NDB_BBK_BITS);
        bbk.copy_bits_from_bitarr(&bits[NDB_BBK1_OFFSET..NDB_BBK1_OFFSET + NDB_BBK1_BITS]);
        bbk.copy_bits_from_bitarr(&bits[NDB_BBK2_OFFSET..NDB_BBK2_OFFSET + NDB_BBK2_BITS]);
        bbk.seek(0);
        bbk
    }

    /// Split a demodulated downlink slot into its type-5 blocks and forward
    /// them to the LMAC. The broadcast block (AACH) is sent first so the upper
    /// MAC can interpret the rest of the slot. `time` is the absolute TDMA time
    /// of the demodulated slot, carried down so the LMAC can attribute each
    /// burst to its timeslot (control vs assigned traffic channel).
    fn split_dl_slot_and_send_to_lmac(queue: &mut MessageQueue, burst: &RxBurstBits<'_>, time: TdmaTime) {
        let train_seq = burst.train_type;
        let bits = burst.bits;

        match train_seq {
            TrainingSequence::SyncTrainSeq => {
                // Synchronization downlink burst (SDB), Clause 9.4.4.2.6:
                // SB1 = BSCH (SYNC), BBK = AACH, SB2 = BNCH (broadcast).
                assert!(bits.len() == TIMESLOT_TYPE4_BITS);

                let bbk = BitBuffer::from_bitarr(&bits[SB_BBK_OFFSET..SB_BBK_OFFSET + SB_BBK_BITS]);
                Self::send_rxblock_to_lmac(
                    queue,
                    train_seq,
                    BurstType::SDB,
                    PhyBlockType::BBK,
                    PhyBlockNum::Undefined,
                    bbk,
                    time,
                );

                let sb1 = BitBuffer::from_bitarr(&bits[SB_BLK1_OFFSET..SB_BLK1_OFFSET + SB_BLK1_BITS]);
                Self::send_rxblock_to_lmac(queue, train_seq, BurstType::SDB, PhyBlockType::SB1, PhyBlockNum::Block1, sb1, time);

                let sb2 = BitBuffer::from_bitarr(&bits[SB_BLK2_OFFSET..SB_BLK2_OFFSET + SB_BLK2_BITS]);
                Self::send_rxblock_to_lmac(queue, train_seq, BurstType::SDB, PhyBlockType::SB2, PhyBlockNum::Block2, sb2, time);
            }

            TrainingSequence::NormalTrainSeq1 => {
                // Normal downlink burst (NDB), Clause 9.4.4.2.5: the full slot
                // is a single logical block spanning both half-slots (SCH_F).
                assert!(bits.len() == TIMESLOT_TYPE4_BITS);

                let bbk = Self::extract_ndb_bbk(bits);
                Self::send_rxblock_to_lmac(
                    queue,
                    train_seq,
                    BurstType::NDB,
                    PhyBlockType::BBK,
                    PhyBlockNum::Undefined,
                    bbk,
                    time,
                );

                let mut blk = BitBuffer::new(NDB_BLK_BITS * 2);
                blk.copy_bits_from_bitarr(&bits[NDB_BLK1_OFFSET..NDB_BLK1_OFFSET + NDB_BLK_BITS]);
                blk.copy_bits_from_bitarr(&bits[NDB_BLK2_OFFSET..NDB_BLK2_OFFSET + NDB_BLK_BITS]);
                blk.seek(0);
                Self::send_rxblock_to_lmac(queue, train_seq, BurstType::NDB, PhyBlockType::NDB, PhyBlockNum::Both, blk, time);
            }

            TrainingSequence::NormalTrainSeq2 => {
                // Normal downlink burst (NDB): two independent half-slot blocks
                // (SCH_HD).
                assert!(bits.len() == TIMESLOT_TYPE4_BITS);

                let bbk = Self::extract_ndb_bbk(bits);
                Self::send_rxblock_to_lmac(
                    queue,
                    train_seq,
                    BurstType::NDB,
                    PhyBlockType::BBK,
                    PhyBlockNum::Undefined,
                    bbk,
                    time,
                );

                let blk1 = BitBuffer::from_bitarr(&bits[NDB_BLK1_OFFSET..NDB_BLK1_OFFSET + NDB_BLK_BITS]);
                Self::send_rxblock_to_lmac(queue, train_seq, BurstType::NDB, PhyBlockType::NDB, PhyBlockNum::Block1, blk1, time);

                let blk2 = BitBuffer::from_bitarr(&bits[NDB_BLK2_OFFSET..NDB_BLK2_OFFSET + NDB_BLK_BITS]);
                Self::send_rxblock_to_lmac(queue, train_seq, BurstType::NDB, PhyBlockType::NDB, PhyBlockNum::Block2, blk2, time);
            }

            other => {
                tracing::warn!("PhyMs: unexpected downlink training sequence {:?}, dropping slot", other);
            }
        }
    }

    /// Number of timeslots the uplink leads... i.e. the granted uplink slot is
    /// this many timeslots after the downlink slot that carried the grant. This
    /// is the fixed TETRA frame alignment (ETSI TS 100 392-2 cl. 9.3.9: "the
    /// ... uplink shall be delayed by the fixed period of 2 timeslots from the
    /// ... downlink"), and is the same offset UMAC's random access uses
    /// (`dltime.add_timeslots(2)`).
    const UPLINK_TIMESLOT_OFFSET: i32 = 2;

    /// Translate the granted uplink slot into the demodulator-local TDMA basis.
    ///
    /// The modulator times a burst as `reference_time + to_int(slot) *
    /// SAMPLES_SLOT`, where `reference_time` is anchored to the demodulator's
    /// *local* slot numbering (the first synchronized slot is numbered 0; see
    /// `demodulator.rs`). UMAC, however, expresses the granted uplink slot in
    /// the **network-absolute** TDMA time it decodes from each BSCH
    /// (`umac_ms.rs`, MAC-SYNC cl. 21.4.4.2). Those two bases differ by the
    /// network frame number in force when the MS synchronized (hundreds of
    /// slots), so feeding the network time straight into the modulator places
    /// the burst hundreds of slots into the future and only silence is emitted.
    ///
    /// Because every uplink is a random-access or reserved transmission at the
    /// fixed DL+2 opportunity, the granted slot is unambiguously
    /// `self.dltime + UPLINK_TIMESLOT_OFFSET` in the local basis, where
    /// `self.dltime` is the just-demodulated downlink slot (kept in the local
    /// basis by `drive_rx`). This gives the correct timeslot-within-frame phase
    /// *and* frame number of the uplink opportunity. With discontinuous TX (the
    /// transmitter is silent between bursts, so the generation frontier is not
    /// pinned ahead of the DAC — see `soapy_dev::TxDsp`), this exact slot is
    /// reachable, so it is transmitted as-is with no frame-advance.
    fn local_uplink_time(&self) -> TdmaTime {
        self.dltime.add_timeslots(Self::UPLINK_TIMESLOT_OFFSET)
    }

    /// Build the modulation bits of an uplink burst from an LMAC transmit
    /// request and tag it with the slot it must be sent in.
    ///
    /// The LMAC has already channel-encoded the MAC block to a type-5 block and
    /// selected the burst type from the logical channel (SCH/F -> Normal Uplink
    /// Burst, SCH/HU -> Control Uplink Burst; ETSI TS 100 392-2 cl. 9.4.4.2).
    /// Here we lay the type-5 block into its burst fields around the training
    /// sequence (the inverse of the BS uplink receiver) via
    /// [`slotter::build_nub`] / [`slotter::build_cub`].
    ///
    /// `time` is the granted uplink slot expressed in the **demodulator-local**
    /// TDMA basis (see [`Self::local_uplink_time`]), which is the basis the
    /// modulator's `reference_time` is anchored to.
    fn build_pending_tx(prim: tetra_saps::tp::TpUnitdataReqSlot, time: TdmaTime) -> PendingTx {
        let mut type5 = prim.blk1.expect("PhyMs uplink burst must carry blk1");
        type5.seek(0);

        let burst: Vec<u8> = match prim.burst_type {
            BurstType::NUB => {
                let mut blk1 = [0u8; NUB_BLK_BITS];
                let mut blk2 = [0u8; NUB_BLK_BITS];
                match prim.train_type {
                    // Full-slot Normal Uplink Burst (SCH/F or TCH/S): one 432-bit
                    // type-5 block spans both half-slots (two 216-bit sub-blocks
                    // bkn1/bkn2), split either side of normal training sequence 1
                    // (cl. 9.4.4.2.4 / Table 9.5).
                    TrainingSequence::NormalTrainSeq1 => {
                        type5.to_bitarr(&mut blk1);
                        type5.to_bitarr(&mut blk2);
                    }
                    // Stolen Normal Uplink Burst (FACCH/STCH stealing, cl. 23):
                    // the two half-slots carry *independent* 216-bit type-5 blocks
                    // separated by normal training sequence 2 (cl. 9.4.4.3.2). The
                    // first half (blk1) is the stolen STCH signalling block, the
                    // second half (blk2) the remaining TCH/S speech half. This
                    // mirrors the BS downlink NDB/NormalTrainSeq2 two-half-block
                    // path in `lmac_bs`.
                    TrainingSequence::NormalTrainSeq2 => {
                        type5.to_bitarr(&mut blk1);
                        let mut half2 = prim.blk2.expect("PhyMs stolen NUB (NormalTrainSeq2) must carry blk2");
                        half2.seek(0);
                        half2.to_bitarr(&mut blk2);
                    }
                    other => panic!("PhyMs: unsupported NUB training sequence {:?}", other),
                }
                slotter::build_nub(prim.train_type, &blk1, &blk2).to_vec()
            }
            BurstType::CUB => {
                // SCH/HU random/reserved access: a single 168-bit control block
                // split either side of the extended training sequence
                // (cl. 9.4.4.2.1 / Table 9.3).
                let mut blk = [0u8; CUB_BLK_BITS * 2];
                type5.to_bitarr(&mut blk);
                slotter::build_cub(&blk).to_vec()
            }
            other => panic!("PhyMs: unsupported uplink burst type {:?}", other),
        };

        PendingTx {
            time,
            burst,
            placement: prim.placement,
            attempt: None,
            presented: false,
        }
    }

    fn emit_physical_feedback(queue: &mut MessageQueue, attempt: AttemptId, disposition: Disposition) {
        queue.push_back(SapMsg {
            sap: Sap::TpSap,
            src: TetraEntity::Phy,
            dest: TetraEntity::Lmac,
            msg: SapMsgInner::TpPhysicalFeedback(PhysicalFeedback { attempt, disposition }),
        });
    }

    /// Adapter evidence, not a generation-frontier inference. `Complete` may
    /// only be supplied at the transport's known full-emission completion point.
    /// Current device methods cannot prove that point or restoration success.
    pub fn physical_feedback(
        &mut self,
        queue: &mut MessageQueue,
        attempt: AttemptId,
        disposition: Disposition,
    ) -> Result<(), FeedbackError> {
        let pending = self
            .pending_tx
            .as_ref()
            .filter(|pending| pending.attempt.as_ref().is_some_and(|token| token.id == attempt))
            .ok_or(FeedbackError::StaleAttempt)?;
        if disposition != Disposition::Deferred {
            pending.attempt.as_ref().unwrap().revoke();
            self.pending_tx = None;
            if self.tx_path_active {
                self.rxtxdev.set_rf_path(RfPath::Rx);
                self.tx_path_active = false;
            }
        }
        Self::emit_physical_feedback(queue, attempt, disposition);
        Ok(())
    }

    fn abandon_pending(&mut self, queue: &mut MessageQueue) {
        self.retire_pending(queue, false);
    }

    fn retire_pending(&mut self, queue: &mut MessageQueue, generated: bool) {
        if let Some(pending) = self.pending_tx.take()
            && let Some(attempt) = pending.attempt
        {
            attempt.revoke();
            if generated && pending.presented && attempt.completion_policy() == CompletionPolicy::LegacyGeneration {
                queue.push_back(SapMsg {
                    sap: Sap::TpSap,
                    src: TetraEntity::Phy,
                    dest: TetraEntity::Lmac,
                    msg: SapMsgInner::TpGenerationFeedback(GenerationFeedback { attempt: attempt.id }),
                });
            } else {
                Self::emit_physical_feedback(
                    queue,
                    attempt.id,
                    if pending.presented {
                        Disposition::PartialUnknown
                    } else {
                        Disposition::Refused
                    },
                );
            }
        }
    }
}

impl<D: RxTxDev + Send + 'static> TetraEntityTrait for PhyMs<D> {
    fn entity(&self) -> TetraEntity {
        TetraEntity::Phy
    }

    fn rx_prim(&mut self, queue: &mut MessageQueue, message: SapMsg) {
        tracing::trace!("rx_prim: {:?}", message);

        match message.sap {
            // Uplink transmit request: build the burst and hold it until the
            // next device transaction schedules it in its granted slot. We do
            // not touch the radio here; drive_rx owns the TX timing.
            Sap::TpSap => {
                let (prim, attempt) = match message.msg {
                    SapMsgInner::TpUnitdataReq(prim) => (prim, None),
                    SapMsgInner::TpPhysicalReq(physical) => (physical.request, Some(physical.attempt)),
                    other => panic!("PhyMs TpSap expected uplink request, got {:?}", other),
                };
                if let Some(token) = attempt.as_ref() {
                    if !token.is_authorized() || self.pending_tx.is_some() {
                        token.revoke();
                        Self::emit_physical_feedback(queue, token.id, Disposition::Refused);
                        return;
                    }
                } else if self.pending_tx.as_ref().is_some_and(|pending| pending.attempt.is_some()) {
                    // A legacy request cannot overwrite immutable owned work.
                    return;
                }
                // Schedule at the exact granted uplink opportunity in the
                // demodulator-local basis (`dltime + 2`, ETSI TS 100 392-2
                // cl. 9.3.9 Frame alignment). `local_uplink_time` recovers that
                // slot's phase in the basis the modulator's `reference_time` is
                // anchored to (see `local_uplink_time`).
                //
                // With discontinuous uplink TX (the transmitter emits nothing
                // between bursts — see `soapy_dev::TxDsp` idle-skip) the TX
                // generation frontier is no longer pinned `dmax` blocks ahead of
                // the DAC: on the next burst the `dmin` fast-forward re-anchors
                // the frontier just ahead of the DAC, so the sweep starts before
                // `dltime + 2` and produces the burst in it. The granted slot is
                // therefore reachable and is honoured *exactly* for both
                // contention random access and reserved bursts (the MAC-END-HU
                // at the BS-granted slot, cl. 23.5.2.2.2) — no frame-advance, no
                // reserved-drop. TETRA has no timing-advance procedure;
                // propagation is absorbed by the uplink guard period
                // (cl. 9.4.3.4).
                let net_time = prim.time;
                let reserved = prim.reserved_access;
                let burst_type = prim.burst_type;
                let train_type = prim.train_type;
                let granted = self.local_uplink_time();

                // Refuse to transmit until the uplink carrier has been derived
                // from the serving cell's SYSINFO and applied to the SDR TX chain
                // (EN 300 392-2 cl. 18.4.2.2). Before that the transmitter sits
                // on a provisional centre (the downlink carrier when no uplink is
                // authored), so emitting here would key energy on the wrong
                // frequency. In normal operation UMAC derives the uplink from the
                // first SYSINFO — well before any uplink is scheduled — so this
                // only guards the pathological ordering, not steady state.
                if !self.tx_frequency_set {
                    if let Some(attempt) = attempt {
                        attempt.revoke();
                        Self::emit_physical_feedback(queue, attempt.id, Disposition::Refused);
                    }
                    tracing::warn!("PhyMs: dropping uplink burst — TX carrier not yet derived from SYSINFO");
                    return;
                }

                if let Some(attempt) = attempt
                    .as_ref()
                    .filter(|_| self.rxtxdev.tx_air_time().is_some_and(|frontier| frontier.diff(granted) > 0))
                {
                    attempt.revoke();
                    Self::emit_physical_feedback(queue, attempt.id, Disposition::Refused);
                    return;
                }
                let mut pending = Self::build_pending_tx(prim, granted);
                pending.attempt = attempt;
                tracing::debug!(
                    scheduled = %pending.time,
                    reserved,
                    network = ?net_time,
                    dl = %self.dltime,
                    bits = pending.burst.len(),
                    burst = ?burst_type,
                    train = ?train_type,
                    "PhyMs: queued uplink burst at exact grant (dltime+2)"
                );
                if self.pending_tx.is_some() {
                    tracing::warn!("PhyMs: overwriting an uplink burst that was not yet transmitted");
                }
                self.pending_tx = Some(pending);
            }
            Sap::TpcSap => {
                match message.msg {
                    // MS runtime downlink retune (**[impl policy]**): the lowest
                    // hop of the MLE-owned scan/cell-selection retune path. PhyMs
                    // owns the SDR, so it applies the retune to the device (which
                    // re-applies its PPM/IF correction).
                    SapMsgInner::TpcTuneReq(prim) => {
                        tracing::info!("PhyMs: retuning downlink to {} Hz (TPC-TUNE)", prim.carrier_hz);
                        self.tx_frequency_set = false;
                        self.abandon_pending(queue);
                        if self.tx_path_active {
                            self.rxtxdev.set_rf_path(RfPath::Rx);
                            self.tx_path_active = false;
                        }
                        self.rxtxdev.set_rx_frequency(prim.carrier_hz as f64);
                        // A retune abandons the old carrier's downlink: drop sync
                        // and reset the acquisition/failure counters so the MS
                        // re-acquires (and re-dwells) promptly on the new carrier
                        // (cl. 18.3.4 scanning cell selection).
                        self.synced = false;
                        self.slots_without_burst = 0;
                        self.slots_since_rssi_report = 0;
                        self.unsynced_cycles = 0;
                    }
                    // MS runtime uplink (TX) retune (**[impl policy]**): the
                    // lowest hop of the camp-time uplink derivation. UMAC derives
                    // the uplink carrier from the serving cell's SYSINFO duplex
                    // parameters (EN 300 392-2 cl. 18.4.2.2) and requests the PHY
                    // move the transmitter. Nothing is transmitted until a burst
                    // is granted, so the retune only takes effect for later
                    // uplink bursts; the guard below refuses to transmit before
                    // the TX carrier has been established.
                    SapMsgInner::TpcTxTuneReq(prim) => {
                        tracing::info!("PhyMs: retuning uplink to {} Hz (TPC-TX-TUNE)", prim.carrier_hz);
                        self.tx_frequency_set = false;
                        self.abandon_pending(queue);
                        if self.tx_path_active {
                            self.rxtxdev.set_rf_path(RfPath::Rx);
                            self.tx_path_active = false;
                        }
                        match self.rxtxdev.set_tx_frequency(prim.carrier_hz as f64) {
                            Ok(()) => self.tx_frequency_set = true,
                            Err(error) => tracing::error!(?error, "PhyMs: uplink retune rejected; TX disabled"),
                        }
                    }
                    SapMsgInner::TpcTxInhibitReq => {
                        self.tx_frequency_set = false;
                        self.abandon_pending(queue);
                        if self.tx_path_active {
                            self.rxtxdev.set_rf_path(RfPath::Rx);
                            self.tx_path_active = false;
                        }
                    }
                    other => {
                        tracing::warn!("PhyMs TpcSap: unhandled primitive {}", other);
                    }
                }
            }
            _ => {
                panic!("PhyMs received unexpected SAP: {:?}", message.sap);
            }
        }
    }

    /// Receive-driven clock source for the MS run loop.
    ///
    /// Blocks on the downlink until the device demodulates a slot, forwards any
    /// decoded bursts to the LMAC, and returns the recovered TDMA time so the
    /// [`crate::MessageRouter`] can drive the stack clock (ETSI TS 100 392-2
    /// clause 7). While unsynchronized, `rxtx_timeslot` keeps consuming RX
    /// samples internally until the synchronization training sequence is found,
    /// so this naturally paces the loop from the air interface.
    ///
    /// When an uplink burst is pending it is handed to the device in the same
    /// transaction, scheduled at its granted slot time. The TX stream stays open
    /// but only carries energy during that slot; the rest of the time an empty
    /// TX slot is passed so the modulator emits silence.
    fn drive_rx(&mut self, queue: &mut MessageQueue) -> Option<TdmaTime> {
        let mut recovered: Option<TdmaTime> = None;
        let mut has_burst = false;
        if self
            .pending_tx
            .as_ref()
            .is_some_and(|pending| pending.attempt.as_ref().is_some_and(|attempt| !attempt.is_authorized()))
        {
            self.abandon_pending(queue);
            if self.tx_path_active {
                self.rxtxdev.set_rf_path(RfPath::Rx);
                self.tx_path_active = false;
            }
        }
        if let Some(pending) = self.pending_tx.as_mut() {
            pending.presented = true;
        }

        // Only present a TX slot when there is a burst to send ("TX only when
        // needed"). The borrow of `self.pending_tx` is confined to this block so
        // the pending burst can be retired afterwards.
        {
            let tx_slots: Vec<TxSlotBits> = match &self.pending_tx {
                Some(pending) => vec![TxSlotBits {
                    time: pending.time,
                    slot: Some(&pending.burst),
                    placement: pending.placement,
                }],
                None => Vec::new(),
            };

            // Half-duplex antenna changeover: point the front end at the PA
            // while a burst is queued. No-op on full-duplex hardware.
            if !tx_slots.is_empty() && !self.tx_path_active {
                self.rxtxdev.set_rf_path(RfPath::Tx);
                self.tx_path_active = true;
            }

            let rx = match self.rxtxdev.rxtx_timeslot(&tx_slots) {
                Ok(rx) => rx,
                Err(error) => {
                    tracing::warn!(?error, "PHY transport outcome unknown");
                    self.abandon_pending(queue);
                    if self.tx_path_active {
                        self.rxtxdev.set_rf_path(RfPath::Rx);
                        self.tx_path_active = false;
                    }
                    return None;
                }
            };

            // The MS uses a single downlink demodulator *channel*, but that
            // channel walks every timeslot of the frame (it advances one slot
            // per demodulated burst, cl. 9.3), so `rx` may contain several
            // slots. Forward each demodulated slot tagged with its recovered
            // TDMA time so the LMAC can attribute bursts to their timeslot
            // (control channel vs an assigned traffic channel on another slot).
            for rx_slot in rx.into_iter().flatten() {
                recovered = Some(rx_slot.time);
                if rx_slot.slot.train_type != TrainingSequence::NotFound {
                    has_burst = true;
                    Self::split_dl_slot_and_send_to_lmac(queue, &rx_slot.slot, rx_slot.time);
                }
            }
        }

        if let Some(time) = recovered {
            self.dltime = time;
            if has_burst {
                // A decodable burst was received: reset the failure counter and,
                // on the transition into sync (initial acquisition or recovery
                // from a declared downlink failure), notify the MLE. On initial
                // acquisition the MLE is not out-of-service, so the recovery
                // indication is an idempotent no-op there.
                self.slots_without_burst = 0;
                let rssi = self.rxtxdev.dl_rssi_dbfs();
                if !self.synced {
                    self.synced = true;
                    self.slots_since_rssi_report = 0;
                    self.unsynced_cycles = 0;
                    tracing::info!(ts = %self.dltime, "PhyMs: downlink synchronized");
                    Self::emit_monitor_ind(queue, true, rssi);
                } else {
                    // Camped: periodically refresh the serving-cell RSSI to the
                    // MLE (reselection input, cl. 18.3.4 / management-UI receive
                    // level). Throttled to one multiframe so this is not a
                    // per-slot flood; only counts decodable slots, so a downlink
                    // failure ramp does not emit spurious "available".
                    self.slots_since_rssi_report = self.slots_since_rssi_report.saturating_add(1);
                    if self.slots_since_rssi_report >= RSSI_REPORT_SLOTS {
                        self.slots_since_rssi_report = 0;
                        Self::emit_monitor_ind(queue, true, rssi);
                    }
                }
            } else if self.synced {
                // Synchronized but this demodulated slot carried no decodable
                // burst (training-sequence/AACH decode failure, cl. 18.3.4.5.3).
                // Declare a serving-cell downlink failure to the MLE once the
                // failure persists past the threshold.
                self.slots_without_burst = self.slots_without_burst.saturating_add(1);
                if self.slots_without_burst >= DOWNLINK_FAILURE_SLOTS {
                    self.synced = false;
                    let rssi = self.rxtxdev.dl_rssi_dbfs();
                    tracing::warn!(
                        ts = %self.dltime,
                        slots = self.slots_without_burst,
                        "PhyMs: serving-cell downlink failure (cl. 18.3.4.5.3)"
                    );
                    Self::emit_monitor_ind(queue, false, rssi);
                }
            }
        } else if !self.synced {
            // No slot was demodulated this cycle and we are not synchronized:
            // the currently-tuned carrier is (so far) empty. Count these
            // sample-paced cycles and, once the dwell window elapses, emit a
            // scan-dwell heartbeat so the MLE scanning engine advances to the
            // next candidate carrier (cl. 18.3.4). Reset after each heartbeat so
            // the next candidate gets a full dwell.
            self.unsynced_cycles = self.unsynced_cycles.saturating_add(1);
            if self.unsynced_cycles >= SCAN_DWELL_CYCLES {
                self.unsynced_cycles = 0;
                Self::emit_scan_dwell_ind(queue, self.rxtxdev.dl_rssi_dbfs());
            }
        }

        // Generation is not physical emission. Strict requests close unknown;
        // explicitly legacy requests use a distinct generation-only SAP event.
        if self.tx_path_active
            && self
                .pending_tx
                .as_ref()
                .is_none_or(|pending| self.rxtxdev.tx_air_time().is_some_and(|now| now.diff(pending.time) > 0))
        {
            self.retire_pending(queue, true);
            self.rxtxdev.set_rf_path(RfPath::Rx);
            self.tx_path_active = false;
        }
        recovered
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetra_config::magentastation::{SharedConfig, from_toml_str};
    use tetra_pdus::phy::traits::rxtx_dev::{RxBurstBits, RxSlotBits, RxTxDevError};
    use tetra_saps::tp::TpUnitdataReqSlot;

    /// Minimal valid MS config (mirrors `example_config/config-ms.toml`).
    const MS_TOML: &str = r#"
config_version = "0.6"
stack_mode = "Ms"

[phy_io]
backend = "SoapySdr"

[phy_io.soapysdr]
tx_freq = 439825000
rx_freq = 430425000
ppm_err = 0
device = "driver=sx"
sample_rate = 600000
rx_antenna = "RX"
tx_antenna = "TX"
rx_gain_lna = 48.0
rx_gain_pga = 8.0
tx_gain_dac = 0.0
tx_gain_mixer = 0.0

[net_info]
mcc = 901
mnc = 9999

[cell_info]
freq_band = 4
main_carrier = 1593
duplex_spacing = 7
custom_duplex_spacing = 9400000
freq_offset = 0
reverse_operation = false
location_area = 1
colour_code = 1

[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []
"#;

    /// A mock RX/TX device that records what the PHY asked the radio to do and
    /// replays a programmable downlink time, so PhyMs uplink scheduling can be
    /// tested without any SDR.
    #[derive(Default)]
    struct MockRxTx {
        /// One entry per `rxtx_timeslot` call: the uplink burst that was
        /// presented as `(slot time, burst bits)`, or `None` if the TX slot was
        /// empty (no burst to send).
        tx_calls: Vec<Option<(TdmaTime, Vec<u8>)>>,
        /// Antenna path switches, in the order they were requested.
        rf_path: Vec<RfPath>,
        /// Downlink TDMA time the next `rxtx_timeslot` call reports.
        next_time: TdmaTime,
        /// True hardware TX frontier the PHY sees via `tx_air_time`. `None`
        /// models "not locked / TX not possible yet".
        next_air_time: Option<TdmaTime>,
        /// When true, the next `rxtx_timeslot` returns a slot carrying a
        /// decodable burst (a valid training sequence); when false it returns a
        /// `NotFound` slot (demodulated but no decodable burst). Used to drive
        /// the radio-link-failure detection tests. An `ExtendedTrainSeq` with no
        /// bits is used so `split_dl_slot_and_send_to_lmac` takes its warn-and-
        /// drop path (no full burst buffer needed).
        rx_burst: bool,
        /// Downlink RSSI (dBFS) the device reports via `dl_rssi_dbfs`.
        dl_rssi: Option<f32>,
        /// Carrier frequencies (Hz) the PHY asked the radio to retune to, in the
        /// order requested via `set_rx_frequency`.
        rx_retunes: Vec<f64>,
        /// Uplink carrier frequencies (Hz) the PHY asked the radio to retune the
        /// transmitter to, in the order requested via `set_tx_frequency`.
        tx_retunes: Vec<f64>,
        reject_tx_retune: bool,
        tx_placements: Vec<TxBurstPlacement>,
        /// When true, `rxtx_timeslot` returns no demodulated slot at all
        /// (models `Mode::DlUnsynchronized` on an empty carrier), so `drive_rx`
        /// returns `None` — used to exercise the scan-dwell heartbeat.
        no_demod: bool,
    }

    impl RxTxDev for MockRxTx {
        fn rxtx_timeslot(&mut self, tx_slot: &[TxSlotBits]) -> Result<Vec<Option<RxSlotBits<'_>>>, RxTxDevError> {
            let record = tx_slot.first().map(|s| (s.time, s.slot.map(<[u8]>::to_vec).unwrap_or_default()));
            self.tx_calls.push(record);
            self.tx_placements.extend(tx_slot.iter().map(|s| s.placement));

            // Model an un-synchronized empty carrier: no slot demodulated, so
            // drive_rx recovers no time and returns None.
            if self.no_demod {
                return Ok(vec![]);
            }

            let time = self.next_time;
            let train_type = if self.rx_burst {
                TrainingSequence::ExtendedTrainSeq
            } else {
                TrainingSequence::NotFound
            };
            Ok(vec![Some(RxSlotBits {
                time,
                // NotFound => drive_rx recovers the time but does not try to
                // split a (non-existent) full downlink burst. ExtendedTrainSeq
                // => a decodable burst is present (drive_rx counts it as sync).
                slot: RxBurstBits { train_type, bits: &[] },
                ..Default::default()
            })])
        }

        fn set_rf_path(&mut self, path: RfPath) {
            self.rf_path.push(path);
        }

        fn tx_air_time(&self) -> Option<TdmaTime> {
            self.next_air_time
        }

        fn dl_rssi_dbfs(&self) -> Option<f32> {
            self.dl_rssi
        }

        fn set_rx_frequency(&mut self, carrier_hz: f64) {
            self.rx_retunes.push(carrier_hz);
        }

        fn set_tx_frequency(&mut self, carrier_hz: f64) -> Result<(), RxTxDevError> {
            self.tx_retunes.push(carrier_hz);
            if self.reject_tx_retune {
                Err(RxTxDevError::TxTuneError)
            } else {
                Ok(())
            }
        }
    }

    fn phy_ms(dev: MockRxTx) -> PhyMs<MockRxTx> {
        let cfg = from_toml_str(MS_TOML).expect("valid MS test config");
        PhyMs::new(SharedConfig::from_parts(cfg, None), dev)
    }

    /// The `set_rx_frequency` retune hook reaches the device: each requested
    /// carrier is delivered in order. (The SoapySDR PPM/IF correction math is
    /// covered by the `soapyio` unit tests; here we check the trait plumbing.)
    #[test]
    fn test_set_rx_frequency_reaches_device() {
        let mut dev = MockRxTx::default();
        dev.set_rx_frequency(430_425_000.0);
        dev.set_rx_frequency(390_000_000.0);
        assert_eq!(dev.rx_retunes, vec![430_425_000.0, 390_000_000.0]);
    }

    /// D-2 (tune plumbing): a TPC-TUNE primitive arriving on the control SAP
    /// makes PhyMs retune the SDR downlink to the requested carrier — the lowest
    /// hop of the MLE-owned scan/cell-selection retune path.
    #[test]
    fn test_tpc_tune_retunes_device() {
        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        let msg = SapMsg {
            sap: Sap::TpcSap,
            src: TetraEntity::Lmac,
            dest: TetraEntity::Phy,
            msg: SapMsgInner::TpcTuneReq(tetra_saps::tpc::TpcTuneReq { carrier_hz: 396_000_000 }),
        };
        phy.rx_prim(&mut queue, msg);

        assert_eq!(
            phy.rxtxdev.rx_retunes.last().copied(),
            Some(396_000_000.0),
            "PhyMs must retune the device to the requested carrier"
        );
    }

    /// A TPC-TX-TUNE primitive on the control SAP makes PhyMs retune the SDR
    /// transmitter to the requested uplink carrier (the lowest hop of the
    /// camp-time uplink derivation, EN 300 392-2 cl. 18.4.2.2) and marks the TX
    /// carrier as established so subsequent uplink bursts may transmit.
    #[test]
    fn test_tpc_tx_tune_retunes_device() {
        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        assert!(!phy.tx_frequency_set, "TX carrier not established at boot");

        let msg = SapMsg {
            sap: Sap::TpcSap,
            src: TetraEntity::Lmac,
            dest: TetraEntity::Phy,
            msg: SapMsgInner::TpcTxTuneReq(tetra_saps::tpc::TpcTxTuneReq { carrier_hz: 430_425_000 }),
        };
        phy.rx_prim(&mut queue, msg);

        assert_eq!(
            phy.rxtxdev.tx_retunes.last().copied(),
            Some(430_425_000.0),
            "PhyMs must retune the transmitter to the derived uplink carrier"
        );
        assert!(phy.tx_frequency_set, "TX carrier marked established after retune");
    }

    #[test]
    fn receive_network_changes_inhibit_old_tx_until_a_fresh_uplink_tune() {
        for downlink_retune in [false, true] {
            let mut phy = phy_ms(MockRxTx::default());
            let mut queue = MessageQueue::new();
            phy.tx_frequency_set = true;
            phy.tx_path_active = true;
            let time = TdmaTime::default().add_timeslots(2);
            phy.rx_prim(&mut queue, cub_uplink_req(time, false));
            assert!(phy.pending_tx.is_some());
            phy.rx_prim(
                &mut queue,
                SapMsg {
                    sap: Sap::TpcSap,
                    src: TetraEntity::Lmac,
                    dest: TetraEntity::Phy,
                    msg: if downlink_retune {
                        SapMsgInner::TpcTuneReq(tetra_saps::tpc::TpcTuneReq { carrier_hz: 439_850_000 })
                    } else {
                        SapMsgInner::TpcTxInhibitReq
                    },
                },
            );
            assert!(!phy.tx_frequency_set);
            assert!(phy.pending_tx.is_none());
            assert!(!phy.tx_path_active);
            assert_eq!(phy.rxtxdev.rf_path, vec![RfPath::Rx]);
            phy.rx_prim(&mut queue, cub_uplink_req(time, false));
            assert!(phy.pending_tx.is_none(), "an old network grant cannot key the old uplink");
            phy.rx_prim(
                &mut queue,
                SapMsg {
                    sap: Sap::TpcSap,
                    src: TetraEntity::Lmac,
                    dest: TetraEntity::Phy,
                    msg: SapMsgInner::TpcTxTuneReq(tetra_saps::tpc::TpcTxTuneReq { carrier_hz: 427_350_000 }),
                },
            );
            assert!(phy.tx_frequency_set);
        }
    }

    #[test]
    fn rejected_tx_retune_disables_initial_and_stale_readiness() {
        for previously_ready in [false, true] {
            let mut phy = phy_ms(MockRxTx {
                reject_tx_retune: true,
                ..Default::default()
            });
            phy.tx_frequency_set = previously_ready;
            let mut queue = MessageQueue::new();
            let ul_time = TdmaTime::default().add_timeslots(2);
            if previously_ready {
                phy.rx_prim(&mut queue, cub_uplink_req(ul_time, false));
                phy.drive_rx(&mut queue);
                assert!(phy.pending_tx.is_some());
                assert!(phy.tx_path_active);
            }
            let tune = || SapMsg {
                sap: Sap::TpcSap,
                src: TetraEntity::Lmac,
                dest: TetraEntity::Phy,
                msg: SapMsgInner::TpcTxTuneReq(tetra_saps::tpc::TpcTxTuneReq { carrier_hz: 430_425_000 }),
            };
            phy.rx_prim(&mut queue, tune());
            assert!(!phy.tx_frequency_set);
            assert!(phy.pending_tx.is_none());
            assert!(!phy.tx_path_active);
            phy.rx_prim(&mut queue, cub_uplink_req(ul_time, false));
            phy.drive_rx(&mut queue);
            assert!(phy.rxtxdev.tx_calls.last().unwrap().is_none(), "no RF burst after rejection");
            if previously_ready {
                assert_eq!(phy.rxtxdev.rf_path, [RfPath::Tx, RfPath::Rx]);
            }

            phy.rxtxdev.reject_tx_retune = false;
            phy.rx_prim(&mut queue, tune());
            phy.rx_prim(&mut queue, cub_uplink_req(ul_time, false));
            assert!(phy.tx_frequency_set);
            assert!(phy.pending_tx.is_some(), "successful retry re-enables TX");
        }
    }

    #[test]
    fn second_subslot_reaches_device_with_local_slot_time() {
        let mut phy = phy_ms(MockRxTx::default());
        phy.tx_frequency_set = true;
        phy.dltime = TdmaTime::from_int(10);
        let mut req = cub_uplink_req(TdmaTime::from_int(800), false);
        let SapMsgInner::TpUnitdataReq(ref mut prim) = req.msg else {
            panic!()
        };
        prim.placement = TxBurstPlacement::Subslot2;
        let mut queue = MessageQueue::new();
        phy.rx_prim(&mut queue, req);
        phy.drive_rx(&mut queue);
        assert_eq!(phy.rxtxdev.tx_placements, [TxBurstPlacement::Subslot2]);
        assert_eq!(phy.rxtxdev.tx_calls[0].as_ref().unwrap().0, TdmaTime::from_int(12));
    }

    /// Safety guard: an uplink burst requested before the TX carrier has been
    /// derived from SYSINFO is dropped (not transmitted on the provisional
    /// centre), so no energy is keyed on the wrong frequency.
    #[test]
    fn test_uplink_dropped_before_tx_tuned() {
        let base = TdmaTime::default();
        let ul_time = base.add_timeslots(2);

        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        // No TPC-TX-TUNE yet: the burst must be dropped.
        phy.rx_prim(&mut queue, cub_uplink_req(ul_time, false));
        assert!(phy.pending_tx.is_none(), "burst dropped before TX carrier derived");

        // After the uplink carrier is established, the same request is queued.
        phy.tx_frequency_set = true;
        phy.rx_prim(&mut queue, cub_uplink_req(ul_time, false));
        assert!(phy.pending_tx.is_some(), "burst queued once TX carrier established");
    }

    /// A TP-UNITDATA request carrying a SCH/HU control block for `time`.
    /// `reserved` marks it as reserved-access (exact-slot-or-drop) vs contention.
    fn cub_uplink_req(time: TdmaTime, reserved: bool) -> SapMsg {
        let type5 = BitBuffer::from_bitarr(&[0u8; CUB_BLK_BITS * 2]);
        SapMsg {
            sap: Sap::TpSap,
            src: TetraEntity::Lmac,
            dest: TetraEntity::Phy,
            msg: SapMsgInner::TpUnitdataReq(TpUnitdataReqSlot {
                train_type: TrainingSequence::ExtendedTrainSeq,
                burst_type: BurstType::CUB,
                bbk: None,
                blk1: Some(type5),
                blk2: None,
                time: Some(time),
                placement: TxBurstPlacement::Subslot1,
                reserved_access: reserved,
            }),
        }
    }

    /// With no pending uplink burst, the PHY presents an empty TX slot (silence)
    /// and never switches the antenna. "TX only when needed."
    #[test]
    fn test_no_burst_transmits_nothing() {
        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        phy.drive_rx(&mut queue);

        assert_eq!(phy.rxtxdev.tx_calls, vec![None], "empty TX slot when nothing pending");
        assert!(phy.rxtxdev.rf_path.is_empty(), "no antenna switch without a burst");
    }

    /// A queued uplink burst is scheduled at the exact granted slot
    /// (`dltime + 2`), presented to the device, the antenna switched to TX, and
    /// once the TX generation frontier passes the scheduled slot the burst is
    /// retired and the antenna handed back to RX.
    #[test]
    fn test_pending_burst_scheduled_then_retired() {
        let base = TdmaTime::default();
        // At rx_prim the PHY's dltime is the default `base`, so the burst is
        // scheduled at the exact granted opportunity base+2 (cl. 9.3.9),
        // independent of the frontier.
        let ul_time = base.add_timeslots(2);

        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        // Uplink TX carrier already derived from SYSINFO (see the TX-tune test);
        // otherwise the burst would be dropped before scheduling.
        phy.tx_frequency_set = true;

        // Upper layers request an uplink transmission.
        phy.rx_prim(&mut queue, cub_uplink_req(ul_time, false));
        assert!(phy.pending_tx.is_some(), "burst queued by rx_prim");
        assert_eq!(
            phy.pending_tx.as_ref().unwrap().time.to_int(),
            ul_time.to_int(),
            "scheduled at the exact granted slot dltime+2"
        );

        // True frontier still before the scheduled slot: burst is presented,
        // antenna switched to TX, burst kept pending.
        phy.rxtxdev.next_time = base.add_timeslots(1);
        phy.rxtxdev.next_air_time = Some(base.add_timeslots(1));
        phy.drive_rx(&mut queue);
        let call0 = phy.rxtxdev.tx_calls[0].as_ref().expect("burst presented on first drive");
        assert_eq!(call0.0.to_int(), ul_time.to_int(), "scheduled at the granted slot time");
        assert_eq!(call0.1.len(), CUB_BURST_BITS, "control uplink burst bits");
        assert_eq!(phy.rxtxdev.rf_path, vec![RfPath::Tx]);
        assert!(phy.pending_tx.is_some(), "kept pending until frontier passes");

        // True frontier now past the scheduled slot: burst still presented this
        // cycle, then retired and antenna returned to RX.
        phy.rxtxdev.next_time = ul_time.add_timeslots(1);
        phy.rxtxdev.next_air_time = Some(ul_time.add_timeslots(1));
        phy.drive_rx(&mut queue);
        assert!(phy.rxtxdev.tx_calls[1].is_some(), "burst presented while still pending");
        assert!(phy.pending_tx.is_none(), "burst retired after frontier passed");
        assert_eq!(phy.rxtxdev.rf_path, vec![RfPath::Tx, RfPath::Rx]);

        // Nothing pending anymore: empty TX slot, no further antenna switching.
        phy.rxtxdev.next_time = ul_time.add_timeslots(2);
        phy.rxtxdev.next_air_time = Some(ul_time.add_timeslots(2));
        phy.drive_rx(&mut queue);
        assert!(phy.rxtxdev.tx_calls[2].is_none(), "TX idle once burst is gone");
        assert_eq!(phy.rxtxdev.rf_path, vec![RfPath::Tx, RfPath::Rx], "no extra switches");
    }

    /// Scheduling is now independent of the TX generation frontier: with
    /// discontinuous TX the granted slot `dltime + 2` (cl. 9.3.9) is always
    /// reachable, so both contention and reserved bursts are queued at exactly
    /// that slot even when the frontier happens to be far ahead — no
    /// frame-advance, no drop.
    #[test]
    fn test_burst_scheduled_at_exact_grant_regardless_of_frontier() {
        let base = TdmaTime::default();
        let granted = base.add_timeslots(2); // dltime(base) + 2

        for reserved in [false, true] {
            let mut phy = phy_ms(MockRxTx::default());
            let mut queue = MessageQueue::new();
            phy.tx_frequency_set = true;

            // Frontier reported far ahead of the opportunity — must not matter.
            phy.rxtxdev.next_air_time = Some(base.add_timeslots(10));
            phy.rx_prim(&mut queue, cub_uplink_req(granted, reserved));

            let pending = phy.pending_tx.as_ref().expect("burst queued at exact grant regardless of frontier");
            assert_eq!(
                pending.time.to_int(),
                granted.to_int(),
                "burst (reserved={reserved}) scheduled at exactly dltime+2"
            );
        }
    }

    /// Count the downlink-monitoring indications the PHY emitted to the MLE and
    /// their availability flags, in order.
    fn monitor_inds(queue: &MessageQueue) -> Vec<bool> {
        queue
            .iter()
            .filter_map(|m| match &m.msg {
                SapMsgInner::TlmbMonitorInd(inner) => {
                    assert_eq!(m.dest, TetraEntity::Mle, "monitor indication addressed to MLE");
                    Some(inner.downlink_available)
                }
                _ => None,
            })
            .collect()
    }

    /// On initial acquisition the PHY emits exactly one "downlink available"
    /// monitoring indication and does not re-emit it on subsequent good slots.
    #[test]
    fn test_downlink_sync_emits_available_once() {
        let mut phy = phy_ms(MockRxTx::default());
        phy.rxtxdev.rx_burst = true;
        let mut queue = MessageQueue::new();

        for _ in 0..5 {
            phy.drive_rx(&mut queue);
        }

        assert!(phy.synced, "synchronized after a decodable burst");
        assert_eq!(monitor_inds(&queue), vec![true], "exactly one available indication");
    }

    /// While camped the PHY refreshes the serving-cell RSSI to the MLE once per
    /// [`RSSI_REPORT_SLOTS`] (not every slot), carrying the device's current
    /// downlink level. The transition indication at sync counts separately.
    #[test]
    fn test_rssi_refreshed_periodically_while_camped() {
        let mut phy = phy_ms(MockRxTx::default());
        phy.rxtxdev.rx_burst = true;
        phy.rxtxdev.dl_rssi = Some(-6.0);
        let mut queue = MessageQueue::new();

        // Sync (1 emit), then exactly RSSI_REPORT_SLOTS more decodable slots to
        // trigger a single periodic refresh.
        for _ in 0..(RSSI_REPORT_SLOTS + 1) {
            phy.drive_rx(&mut queue);
        }

        let rssis: Vec<Option<f32>> = queue
            .iter()
            .filter_map(|m| match &m.msg {
                SapMsgInner::TlmbMonitorInd(inner) => {
                    assert!(inner.downlink_available, "camped indications report available");
                    Some(inner.rssi_dbfs)
                }
                _ => None,
            })
            .collect();

        assert_eq!(
            rssis,
            vec![Some(-6.0), Some(-6.0)],
            "one sync + one periodic RSSI refresh, both carrying the current level"
        );
    }

    /// After sync, a sustained run of demodulated-but-undecodable slots (past
    /// the threshold) makes the PHY declare a downlink failure exactly once
    /// (cl. 18.3.4.5.3); a shorter gap does not.
    #[test]
    fn test_downlink_failure_declared_after_threshold() {
        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        // Acquire sync.
        phy.rxtxdev.rx_burst = true;
        phy.drive_rx(&mut queue);
        assert!(phy.synced);

        // A gap shorter than the threshold: no failure yet.
        phy.rxtxdev.rx_burst = false;
        for _ in 0..(DOWNLINK_FAILURE_SLOTS - 1) {
            phy.drive_rx(&mut queue);
        }
        assert!(phy.synced, "still in service below the failure threshold");
        assert_eq!(monitor_inds(&queue), vec![true], "no failure indication yet");

        // Cross the threshold: exactly one failure indication.
        phy.drive_rx(&mut queue);
        assert!(!phy.synced, "downlink failure declared at the threshold");
        assert_eq!(monitor_inds(&queue), vec![true, false]);

        // Further missing slots do not re-declare failure.
        for _ in 0..10 {
            phy.drive_rx(&mut queue);
        }
        assert_eq!(monitor_inds(&queue), vec![true, false], "failure declared only once");
    }

    /// After a declared failure, the return of a decodable burst re-syncs and
    /// emits a "downlink available" recovery indication.
    #[test]
    fn test_downlink_recovery_emits_available() {
        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        phy.rxtxdev.rx_burst = true;
        phy.drive_rx(&mut queue);

        // Drive a full failure.
        phy.rxtxdev.rx_burst = false;
        for _ in 0..DOWNLINK_FAILURE_SLOTS {
            phy.drive_rx(&mut queue);
        }
        assert!(!phy.synced);
        assert_eq!(monitor_inds(&queue), vec![true, false]);

        // Recover: a decodable burst returns.
        phy.rxtxdev.rx_burst = true;
        phy.drive_rx(&mut queue);
        assert!(phy.synced, "re-synchronized on burst return");
        assert_eq!(monitor_inds(&queue), vec![true, false, true], "recovery indication emitted");
    }

    /// Count the scan-dwell heartbeats the PHY emitted to the MLE.
    fn scan_dwell_count(queue: &MessageQueue) -> usize {
        queue
            .iter()
            .filter(|m| match &m.msg {
                SapMsgInner::TlmbScanDwellInd(_) => {
                    assert_eq!(m.dest, TetraEntity::Mle, "scan-dwell addressed to MLE");
                    true
                }
                _ => false,
            })
            .count()
    }

    /// D-3: while unsynchronized on an empty carrier, `drive_rx` returns no slot;
    /// after [`SCAN_DWELL_CYCLES`] such cycles the PHY emits exactly one
    /// scan-dwell heartbeat to the MLE (so scanning advances), carrying the
    /// device's current downlink level, then re-arms for the next dwell.
    #[test]
    fn test_unsynced_dwell_emits_scan_dwell_ind() {
        let mut phy = phy_ms(MockRxTx::default());
        phy.rxtxdev.no_demod = true;
        phy.rxtxdev.dl_rssi = Some(-97.0);
        let mut queue = MessageQueue::new();

        // Just below the threshold: no heartbeat yet.
        for _ in 0..(SCAN_DWELL_CYCLES - 1) {
            phy.drive_rx(&mut queue);
        }
        assert_eq!(scan_dwell_count(&queue), 0, "no heartbeat below the dwell window");

        // Cross the threshold: exactly one heartbeat.
        phy.drive_rx(&mut queue);
        assert_eq!(scan_dwell_count(&queue), 1, "one heartbeat at the dwell window");
        let dwell = queue
            .iter()
            .find_map(|m| match &m.msg {
                SapMsgInner::TlmbScanDwellInd(inner) => Some(inner.rssi_dbfs),
                _ => None,
            })
            .unwrap();
        assert_eq!(dwell, Some(-97.0), "heartbeat carries the current downlink level");

        // Re-arms: another full dwell window yields a second heartbeat.
        for _ in 0..SCAN_DWELL_CYCLES {
            phy.drive_rx(&mut queue);
        }
        assert_eq!(scan_dwell_count(&queue), 2, "re-armed for the next candidate");
    }

    /// D-3: once synchronized, an un-demodulated cycle does NOT emit a scan-dwell
    /// heartbeat — the dwell heartbeat is only for the unsynchronized scan.
    #[test]
    fn test_no_scan_dwell_while_synced() {
        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        // Acquire sync.
        phy.rxtxdev.rx_burst = true;
        phy.drive_rx(&mut queue);
        assert!(phy.synced);

        // Now stop demodulating entirely (recovered None) for many cycles.
        phy.rxtxdev.no_demod = true;
        for _ in 0..(SCAN_DWELL_CYCLES * 2) {
            phy.drive_rx(&mut queue);
        }
        assert_eq!(scan_dwell_count(&queue), 0, "no scan-dwell heartbeat while synced");
    }

    /// D-3: a TPC-TUNE retune drops synchronization and resets the acquisition
    /// counters, so the MS re-acquires (and re-dwells) on the new carrier.
    #[test]
    fn test_tpc_tune_resets_sync() {
        let mut phy = phy_ms(MockRxTx::default());
        let mut queue = MessageQueue::new();

        // Acquire sync first.
        phy.rxtxdev.rx_burst = true;
        phy.drive_rx(&mut queue);
        assert!(phy.synced, "synced before retune");

        // Retune: sync is dropped.
        let msg = SapMsg {
            sap: Sap::TpcSap,
            src: TetraEntity::Lmac,
            dest: TetraEntity::Phy,
            msg: SapMsgInner::TpcTuneReq(tetra_saps::tpc::TpcTuneReq { carrier_hz: 396_000_000 }),
        };
        phy.rx_prim(&mut queue, msg);

        assert!(!phy.synced, "retune drops synchronization");
        assert_eq!(phy.unsynced_cycles, 0, "dwell counter reset on retune");
        assert_eq!(phy.slots_without_burst, 0, "failure counter reset on retune");
    }
}
