//! Cross-target layout probe. Compile with --emit=llvm-ir; no execution or
//! runtime is needed to read the literal target-size constants.
#![no_std]

use core::mem::{align_of, size_of};
use tetra_ms_core::{cmce, llc, mac, mle, mm, profile::*, random_access, reassembly, sds};

#[repr(C)]
pub struct DefaultStorage {
    pub llc: llc::LlcCore,
    pub mac: mac::MsMac,
    pub random_access: random_access::MsRandomAccess,
    pub access_params: random_access::AccessParamStore,
    pub reassembly: reassembly::MsReassembly,
    pub mle: mle::MleCore,
    pub mm: mm::MmCore,
    pub cmce: cmce::CmceCore,
    pub sds: sds::SdsCore,
}

#[repr(C)]
pub struct HandsetStorage {
    pub llc: HandsetLlc,
    pub mac: HandsetMac,
    pub random_access: HandsetRandomAccess,
    pub access_params: HandsetAccessParams,
    pub reassembly: HandsetReassembly,
    pub mle: HandsetMle,
    pub mm: HandsetMm,
    pub cmce: HandsetCmce,
    pub sds: HandsetSds,
}

#[unsafe(no_mangle)]
pub static DEFAULT_LAYOUT: [u32; 20] = [
    size_of::<llc::LlcCore>() as u32,
    align_of::<llc::LlcCore>() as u32,
    size_of::<mac::MsMac>() as u32,
    align_of::<mac::MsMac>() as u32,
    size_of::<random_access::MsRandomAccess>() as u32,
    align_of::<random_access::MsRandomAccess>() as u32,
    size_of::<random_access::AccessParamStore>() as u32,
    align_of::<random_access::AccessParamStore>() as u32,
    size_of::<reassembly::MsReassembly>() as u32,
    align_of::<reassembly::MsReassembly>() as u32,
    size_of::<mle::MleCore>() as u32,
    align_of::<mle::MleCore>() as u32,
    size_of::<mm::MmCore>() as u32,
    align_of::<mm::MmCore>() as u32,
    size_of::<cmce::CmceCore>() as u32,
    align_of::<cmce::CmceCore>() as u32,
    size_of::<sds::SdsCore>() as u32,
    align_of::<sds::SdsCore>() as u32,
    size_of::<DefaultStorage>() as u32,
    align_of::<DefaultStorage>() as u32,
];

#[unsafe(no_mangle)]
pub static HANDSET_LAYOUT: [u32; 20] = [
    size_of::<HandsetLlc>() as u32,
    align_of::<HandsetLlc>() as u32,
    size_of::<HandsetMac>() as u32,
    align_of::<HandsetMac>() as u32,
    size_of::<HandsetRandomAccess>() as u32,
    align_of::<HandsetRandomAccess>() as u32,
    size_of::<HandsetAccessParams>() as u32,
    align_of::<HandsetAccessParams>() as u32,
    size_of::<HandsetReassembly>() as u32,
    align_of::<HandsetReassembly>() as u32,
    size_of::<HandsetMle>() as u32,
    align_of::<HandsetMle>() as u32,
    size_of::<HandsetMm>() as u32,
    align_of::<HandsetMm>() as u32,
    size_of::<HandsetCmce>() as u32,
    align_of::<HandsetCmce>() as u32,
    size_of::<HandsetSds>() as u32,
    align_of::<HandsetSds>() as u32,
    size_of::<HandsetStorage>() as u32,
    align_of::<HandsetStorage>() as u32,
];

// In order: LLC pending, unitdata, ACKs, links, actions; MAC transfers,
// stolen, audio, groups; MLE actions, scan, survey; MM actions;
// CMCE calls, originations, actions; SDS references, actions.
#[unsafe(no_mangle)]
pub static DEFAULT_QUEUES: [u32; 18] = [
    llc::MEMORY_FOOTPRINT.pending_queue,
    llc::MEMORY_FOOTPRINT.udata_queue,
    llc::MEMORY_FOOTPRINT.ack_queue,
    llc::MEMORY_FOOTPRINT.links,
    llc::MEMORY_FOOTPRINT.action_queue,
    mac::MsMac::TRANSFER_QUEUE_BYTES as u32,
    mac::MsMac::STOLEN_QUEUE_BYTES as u32,
    mac::MsMac::AUDIO_QUEUE_BYTES as u32,
    mac::MsMac::GROUP_FILTER_BYTES as u32,
    mle::MEMORY_FOOTPRINT.action_queue,
    mle::MEMORY_FOOTPRINT.scan_candidates,
    mle::MEMORY_FOOTPRINT.survey_candidates,
    mm::MmCore::ACTION_QUEUE_BYTES as u32,
    cmce::CmceCore::CALL_STORAGE_BYTES as u32,
    cmce::CmceCore::ORIGINATION_STORAGE_BYTES as u32,
    cmce::CmceCore::ACTION_STORAGE_BYTES as u32,
    sds::SdsCore::REFERENCE_BYTES as u32,
    sds::SdsCore::ACTION_QUEUE_BYTES as u32,
];

#[unsafe(no_mangle)]
pub static HANDSET_QUEUES: [u32; 18] = [
    HandsetLlc::MEMORY_FOOTPRINT.pending_queue,
    HandsetLlc::MEMORY_FOOTPRINT.udata_queue,
    HandsetLlc::MEMORY_FOOTPRINT.ack_queue,
    HandsetLlc::MEMORY_FOOTPRINT.links,
    HandsetLlc::MEMORY_FOOTPRINT.action_queue,
    HandsetMac::TRANSFER_QUEUE_BYTES as u32,
    HandsetMac::STOLEN_QUEUE_BYTES as u32,
    HandsetMac::AUDIO_QUEUE_BYTES as u32,
    HandsetMac::GROUP_FILTER_BYTES as u32,
    HandsetMle::MEMORY_FOOTPRINT.action_queue,
    HandsetMle::MEMORY_FOOTPRINT.scan_candidates,
    HandsetMle::MEMORY_FOOTPRINT.survey_candidates,
    HandsetMm::ACTION_QUEUE_BYTES as u32,
    HandsetCmce::CALL_STORAGE_BYTES as u32,
    HandsetCmce::ORIGINATION_STORAGE_BYTES as u32,
    HandsetCmce::ACTION_STORAGE_BYTES as u32,
    HandsetSds::REFERENCE_BYTES as u32,
    HandsetSds::ACTION_QUEUE_BYTES as u32,
];

/// Initializers are independently borrowed so a caller can supply disjoint
/// static storage without constructing a second complete grouped object.
pub fn initialize_mac(storage: &mut core::mem::MaybeUninit<HandsetMac>) -> &mut HandsetMac {
    HandsetMac::init_in_place(storage)
}

pub fn initialize_llc(storage: &mut core::mem::MaybeUninit<HandsetLlc>, own_issi: u32) -> Result<&mut HandsetLlc, llc::LlcError> {
    HandsetLlc::init_in_place(storage, llc::LlcConfig { own_issi })
}

pub fn initialize_mle(storage: &mut core::mem::MaybeUninit<HandsetMle>) -> &mut HandsetMle {
    HandsetMle::init_in_place(storage)
}

pub fn initialize_mm<'a>(
    storage: &'a mut core::mem::MaybeUninit<HandsetMm>,
    config: mm::Config,
    groups: &[u32],
) -> Result<&'a mut HandsetMm, mm::Error> {
    HandsetMm::init_in_place(storage, config, groups)
}

pub fn initialize_cmce(storage: &mut core::mem::MaybeUninit<HandsetCmce>) -> &mut HandsetCmce {
    HandsetCmce::init_in_place(storage)
}

pub fn initialize_sds(storage: &mut core::mem::MaybeUninit<HandsetSds>) -> &mut HandsetSds {
    HandsetSds::init_in_place(storage)
}
