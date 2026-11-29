#ifndef TETRA_MAC_METADATA_H
#define TETRA_MAC_METADATA_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* Optional additive ABI-v1 metadata, 44 bytes / alignment4. Raw/reserved codes
 * are retained; no power mapping, band qualification or transmit permission
 * is implied. kind0 RESOURCE, kind1 SYSINFO; flags1 power, flags2 CCK present.
 * Input is CRC-valid decoded MSB-first control data. Output stays untouched
 * on any error; initialize size and abi_version before calling.
 */
struct tetra_mac_metadata {
    uint32_t size, abi_version, kind, flags, power_control, num_of_csch;
    uint32_t ms_txpwr_max_cell, rxlev_access_min, access_parameter;
    uint32_t radio_dl_timeout, cck_id;
};
int32_t tetra_ms_mac_decode_metadata(const uint8_t *pdu, uint32_t bytes,
                                    uint32_t bits, uint32_t kind,
                                    struct tetra_mac_metadata *output);
#ifdef __cplusplus
}
#endif
#endif
