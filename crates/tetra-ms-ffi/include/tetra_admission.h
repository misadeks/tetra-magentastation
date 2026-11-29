#ifndef TETRA_ADMISSION_H
#define TETRA_ADMISSION_H
#include <stdint.h>

#define TETRA_MS_ADMISSION_ACTIVE 0u
#define TETRA_MS_ADMISSION_RECEIVE_ONLY 1u
#define TETRA_MS_RECEIVE_ONLY (-17)

#ifdef __cplusplus
extern "C" {
#endif
/* Additive ABI-v1 operations. Set EVERY participating component before input.
 * Changing mode with live work returns RECEIPT_BUSY. Explicit reset cancels
 * caller-owned work and preserves admission; initialization defaults to active.
 * Receive-only preserves receive/classification but forbids uplink/registration.
 * Suppression notices: MLE action15, CMCE action6, SDS action7 (no wire PDU).
 */
int32_t tetra_ms_set_admission(void *storage, uint32_t mode);
/* MAC setter also sets its contained random-access component atomically. */
int32_t tetra_ms_mac_set_admission(void *storage, uint32_t mode);
int32_t tetra_mle_set_admission(void *storage, uint32_t mode);
int32_t tetra_cmce_set_admission(void *storage, uint32_t mode);
int32_t tetra_sds_set_admission(void *storage, uint32_t mode);
int32_t tetra_ms_mm_set_admission(void *storage, uint32_t mode);
#ifdef __cplusplus
}
#endif
#endif
