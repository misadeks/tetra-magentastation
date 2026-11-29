//! Additive decoded metadata; ABI-v1 action fields retain their meanings.
use crate::{ABI_MISMATCH, ABI_VERSION, ARGUMENT, CAPACITY, boundary, disjoint_region};
use core::{ffi::c_void, mem::size_of};
use tetra_ms_core::{mac::downlink, types::BitView};

#[derive(Default)]
#[repr(C)]
pub struct Metadata {
    pub size: u32,
    pub abi_version: u32,
    /// 0 RESOURCE, 1 SYSINFO.
    pub kind: u32,
    /// bit0 power present, bit1 CCK identifier present.
    pub flags: u32,
    pub power_control: u32,
    pub num_of_csch: u32,
    pub ms_txpwr_max_cell: u32,
    pub rxlev_access_min: u32,
    pub access_parameter: u32,
    pub radio_dl_timeout: u32,
    pub cck_id: u32,
}
const _: () = assert!(size_of::<Metadata>() == 44 && core::mem::align_of::<Metadata>() == 4);

/// # Safety
/// PDU must contain `bytes` live readable bytes. Output must be initialized,
/// writable, aligned, disjoint and exclusively accessed. Input is already
/// FEC-decoded/CRC-validated MSB-first control data, not coded samples.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tetra_ms_mac_decode_metadata(pdu: *const u8, bytes: u32, bits: u32, kind: u32, output: *mut Metadata) -> i32 {
    boundary(|| {
        if bytes > 512 || bits > u32::from(u16::MAX) {
            return Err(CAPACITY);
        }
        disjoint_region(pdu.cast_mut().cast::<c_void>(), bytes, output)?;
        // SAFETY: Pointer/range checks precede reads; the caller supplies live memory.
        let out = unsafe { &mut *output };
        if out.size != size_of::<Metadata>() as u32 || out.abi_version != ABI_VERSION {
            return Err(ABI_MISMATCH);
        }
        // SAFETY: Caller guarantees bytes accessible; bounded length validated above.
        let data = unsafe { core::slice::from_raw_parts(pdu, bytes as usize) };
        let view = BitView::new(data, bits as u16).map_err(crate::mac::bit_error)?;
        let mut metadata = Metadata {
            size: size_of::<Metadata>() as u32,
            abi_version: ABI_VERSION,
            kind,
            ..Metadata::default()
        };
        match kind {
            0 => {
                let resource = downlink::resource(view).map_err(crate::mac::decode_error)?;
                resource.payload(view).map_err(crate::mac::bit_error)?;
                if let Some(power) = resource.power_control {
                    metadata.flags |= 1;
                    metadata.power_control = u32::from(power);
                }
            }
            1 => {
                let info = downlink::sysinfo(view).map_err(crate::mac::decode_error)?;
                metadata.num_of_csch = u32::from(info.num_of_csch);
                metadata.ms_txpwr_max_cell = u32::from(info.ms_txpwr_max_cell);
                metadata.rxlev_access_min = u32::from(info.rxlev_access_min);
                metadata.access_parameter = u32::from(info.access_parameter);
                metadata.radio_dl_timeout = u32::from(info.radio_dl_timeout);
                if let Some(cck) = info.cck_id {
                    metadata.flags |= 2;
                    metadata.cck_id = u32::from(cck);
                }
            }
            _ => return Err(ARGUMENT),
        }
        *out = metadata;
        Ok(())
    })
}
