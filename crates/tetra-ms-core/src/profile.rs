//! Coherent native storage profiles. Wire lengths and protocol timers do not
//! depend on these bounds. The default aliases in each component remain hosted
//! and ABI-v1 compatible.

/// Two concurrent simplex calls and one unidentified outgoing setup.
pub type HandsetCmce = crate::cmce::CmceEngine<2, 1, 4>;
/// Two acknowledged commands, two unitdata commands, two ACKs and two peers.
/// One tick reserves all six possible outputs before advancing any receipt.
pub type HandsetLlc = crate::llc::LlcEngine<2, 2, 2, 2, 6>;
/// Four queued transfers in addition to the active transfer, four stolen blocks,
/// four two-frame speech blocks, and 64 unique group filters.
pub type HandsetMac = crate::mac::MacEngine<u32, 4, 4, 4, 64>;
/// Strict physical ownership for the matching MAC storage.
pub type HandsetHandoff = crate::mac::ownership::Handoff<u32, 4, 4, 4, 64>;
/// Sixteen scan and sixteen survey candidates, full 64-entry identity output,
/// and the four-action heartbeat burst.
pub type HandsetMle = crate::mle::MleEngine<16, 4>;
/// Full 63-element group wire lists, with five reserved event-output slots.
pub type HandsetMm = crate::mm::MmEngine<5>;
/// Eight concurrent report references (any of the 256 values), two event outputs.
pub type HandsetSds = crate::sds::SdsEngine<8, 2>;
pub type HandsetReassembly = crate::reassembly::MsReassembly;
pub type HandsetRandomAccess = crate::random_access::MsRandomAccess;
pub type HandsetAccessParams = crate::random_access::AccessParamStore;

/// Sum of the nine native component objects for this compilation target.
/// Excludes grouped padding, caller configuration, retained handoffs, PHY/DSP,
/// codec, platform queues, and stacks. This is not a firmware RAM watermark.
pub const HANDSET_COMPONENT_STATE_BYTES: u32 = (core::mem::size_of::<HandsetCmce>()
    + core::mem::size_of::<HandsetLlc>()
    + core::mem::size_of::<HandsetMac>()
    + core::mem::size_of::<HandsetMle>()
    + core::mem::size_of::<HandsetMm>()
    + core::mem::size_of::<HandsetSds>()
    + core::mem::size_of::<HandsetReassembly>()
    + core::mem::size_of::<HandsetRandomAccess>()
    + core::mem::size_of::<HandsetAccessParams>()) as u32;

const _: () = {
    assert!(HANDSET_COMPONENT_STATE_BYTES <= 24_576);
    assert!(core::mem::size_of::<HandsetLlc>() <= 4_096);
    assert!(core::mem::size_of::<HandsetMac>() <= 6_144);
    assert!(core::mem::size_of::<HandsetMle>() <= 2_560);
    assert!(core::mem::size_of::<HandsetMm>() <= 3_584);
    assert!(core::mem::size_of::<HandsetCmce>() <= 2_048);
    assert!(core::mem::size_of::<HandsetSds>() <= 1_024);
};
