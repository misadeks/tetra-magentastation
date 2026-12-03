# Supplementary-service application primitive catalog

This is the TNSS companion to the [MS application-SAP inventory](MS_USER_SAP.md).
It inventories primitive names, kinds and source clauses in the 23 located
392-12 supplementary-service specifications. **These services are not exposed
by MagentaStation's current external interface.** Listing a primitive is not an
implementation, a JSON payload definition or a conformance claim.

Research date: 2026-12-03. Each service below pins its own source edition;
newer EN editions are not silently substituted into the project's TS 100 392-2
V3.10.1 implementation baseline.

EN 300 392-9 V1.7.1 clause 5.1 gives the naming convention
`TNSS-<service>-<primitive> <kind>`. The sections below omit the common prefix:
for example, CLIR `INVOCATION R` means `TNSS-CLIR-INVOCATION request`.
**R** = request, **I** = indication, **Rs** = response, **C** = confirm.
Names retain the source's spaces/hyphens; those are not proposed wire spellings.
An `ACK` in a primitive's name does not determine its kind.

The inventory was checked against primitive lists and per-primitive clause
headings in extracted official PDF text. Table references are secondary
navigation aids, not a reproduction of parameter tables. Where no table is
listed, **do not infer that the primitive has no parameters**: read the cited
clause and its references. Editorial inconsistencies are recorded rather than
resolved by inventing a new primitive. Parameter schemas, conditional fields,
roles, authorization and actual procedures require the cited source before
implementing a service.

## Generic notification

[EN 300 392-9 V1.7.1](https://www.etsi.org/deliver/etsi_en/300300_300399/30039209/01.07.01_60/en_30039209v010701p.pdf)
clause 5.2 defines the generic NOTIFICATION indication, carrying the notification
indicator. It is not a request/confirm pair and should not be confused with
TNCC-NOTIFY or an arbitrary application toast.

## 12-1: Call identification (CLIP, CLIR, COLP, COLR)

Source: [EN 300 392-12-1 V1.2.2 (2007-08)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921201/01.02.02_60/en_3003921201v010202p.pdf).

| Service / primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| CLIP INFORM1 | I | 4.1.1.3 | 1 |
| CLIR INVOCATION | R | 4.1.3.2.1 | 2 |
| CLIR INFORM2 | I | 4.1.3.2.2 | 3 |
| CLIR INFORM3 | I | 4.1.3.2.3 | Refers to Table 1 |
| COLP INFORM4 | I | 5.1.1.3 | 12 |
| COLR INVOCATION | R | 5.1.3.2.1 | 13 |
| COLR INFORM5 | I | 5.1.3.2.2 | 14 |
| COLR INFORM6 | I | 5.1.3.2.3 | See clause |

## 12-2: Call report (CR)

Source: [ETS 300 392-12-2 edition 1 (2000-09)](https://www.etsi.org/deliver/etsi_i_ets/300300_300399/3003921202/01_60/ets_3003921202e01p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| CALL REPORT | I | 4.2.1 | 1 |
| CALL REPORT | R | 4.2.2 | 2 |
| CALL REPORTING | I | 4.2.3 | 3 |
| CALL-INFO-RETENTION | I | 4.2.4 | 4 |

The primitive list hyphenates names that the clause headings render with spaces.
This catalog preserves the clause wording rather than declaring a new encoding.

## 12-3: Talking party identification (TPI)

Source: [EN 300 392-12-3 V1.3.1 (2006-04)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921203/01.03.01_60/en_3003921203v010301p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ACTIVATE | I | 4.2.1 | 1 |
| ACTIVATE | R | 4.2.2 | 2 |
| DEFINE | I | 4.2.3 | 3 |
| DEFINE | R | 4.2.4 | 4 |
| INFORM | I | 4.2.5 | 5 |
| INTERROGATE | I | 4.2.6 | 6 |
| INTERROGATE | R | 4.2.7 | 7 |
| INTERROGATE BY NAME | I | 4.2.8 | 8 |
| INTERROGATE BY NAME | R | 4.2.9 | 9 |

## 12-4: Call forwarding (CF)

Source: [EN 300 392-12-4 V1.4.1 (2016-07)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921204/01.04.01_60/en_3003921204v010401p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ACTIVATE | R | 4.2.1 | 1 |
| ACTIVATE ACK | I | 4.2.2 | 2 |
| DELETE | R | 4.2.3 | 3 |
| DELETE ACK | I | 4.2.4 | 4 |
| DISABLE | R | 4.2.5 | 5 |
| DISABLE ACK | I | 4.2.6 | 6 |
| ENABLE | R | 4.2.7 | 7 |
| ENABLE ACK | I | 4.2.8 | 8 |
| INFORM2 | I | 4.2.9 | 9 |
| INFORM5 | I | 4.2.10 | 10 |
| INFORM8 | I | 4.2.11 | 11 |
| INFORM9 | I | 4.2.12 | 12 |
| INTERROGATE | R | 4.2.13 | 13 |
| INTERROGATE ACK | I | 4.2.14 | 14 |
| INTERROGATE2 | R | 4.2.15 | 15 |
| INTERROGATE2 ACK | I | 4.2.16 | 16 |
| CHANGE ACTIVATION | R | 4.2.17 | 17 |
| CHANGE ACTIVATION ACK | I | 4.2.18 | 18 |
| PARAMETERISE | R | 4.2.19 | 19 |
| PARAMETERISE ACK | I | 4.2.20 | 20 |
| INTERROGATE STATUS | R | 4.2.21 | 21 |
| INTERROGATE STATUS ACK | I | 4.2.22 | 22 |

## 12-5: List search call (LSC)

Source: [ETS 300 392-12-5 edition 1 (2000-09)](https://www.etsi.org/deliver/etsi_i_ets/300300_300399/3003921205/01_60/ets_3003921205e01p.pdf).

| Primitive | Kinds in clause headings | Clause | Table |
| --- | --- | --- | --- |
| ACTIVATE | R, I | 4.2.1 | 1 |
| ACTIVATE ACK | Rs, C | 4.2.2 | 2 |
| DEACTIVATE | R, I | 4.2.3 | 3 |
| DEACTIVATE ACK | Rs, C | 4.2.4 | 4 |
| DEFINE | R, I | 4.2.5 | 5 |
| DEFINE ACK | Rs, C | 4.2.6 | 6 |
| INTERROGATE | R, I | 4.2.7 | 7 |
| INTERROGATE ACK | Rs, C | 4.2.8 | 8 |
| LSC INVOKED | R, I | 4.2.9 | 9 |
| LSC INVOKED FOR CALLING USER | R, I | 4.2.10 | 10 |

The service list also describes ACK primitives and LSC INVOKED as indications.
The list and detailed headings disagree on kinds; the table above identifies
the heading interpretation rather than silently normalizing the discrepancy.

## 12-6: Call authorized by dispatcher (CAD)

Source: [EN 300 392-12-6 V1.3.1 (2006-02)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921206/01.03.01_60/en_3003921206v010301p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ACCEPT | Rs | 5.2.1 | See clause |
| ACCEPTED | I | 5.2.2 | See clause |
| ACTIVATE | I | 5.2.3 | 1 |
| ACTIVATE | R | 5.2.4 | 2 |
| CANCEL | I | 5.2.5 | See clause |
| DEACTIVATE | I | 5.2.6 | 3 |
| DEACTIVATE | R | 5.2.7 | 4 |
| DEFINE | I | 5.2.8 | 5 |
| DEFINE | R | 5.2.9 | 6 |
| DIVERT | Rs | 5.2.10 | See clause |
| DIVERTED | I | 5.2.11 | 7 |
| INTERCEPTED | I | 5.2.12 | 8 |
| INTERROGATE | I | 5.2.13 | 9 |
| INTERROGATE | R | 5.2.14 | 10 |
| REJECTED | I | 5.2.15 | 11 |
| REJECT | Rs | 5.2.16 | 12 |
| REQUEST | I | 5.2.17 | 13 |

## 12-7: Short number addressing (SNA)

Source: [ETS 300 392-12-7 edition 1 (2000-04)](https://www.etsi.org/deliver/etsi_i_ets/300300_300399/3003921207/01_60/ets_3003921207e01p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ASSIGN | I | 4.2.3 | 1 |
| DEFINE | R | 4.2.4 | 2 |
| DEFINE ACK | I | 4.2.5 | 3 |
| INTERROGATE | R | 4.2.6 | 4 |
| INTERROGATE ACK | I | 4.2.7 | 5 |
| INVOKE | R | 4.2.8 | 6 |
| INVOKE FAILURE | I | 4.2.9 | 7 |
| SS SUPPORT INFO | I | 4.2.10 | 8 |

Clauses 4.2.1 and 4.2.2 are void, not missing application messages.

## 12-8: Area selection (AS)

Source: [EN 300 392-12-8 V1.2.1 (2010-07)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921208/01.02.01_60/en_3003921208v010201p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ASSIGN | I | 4.2.1 | 1 |
| DEFINE | R | 4.2.2 | 2 |
| DEFINE ACK | I | 4.2.3 | 3 |
| INTERROGATE | R | 4.2.4 | 4 |
| INTERROGATE ACK | I | 4.2.5 | 5 |
| INVOKE | R | 4.2.6 | 6 |
| INVOCATION FAILURE | I | 4.2.7 | 7 |

## 12-9: Access priority (AP)

Source: [ETS 300 392-12-9 edition 1 (1998-10)](https://www.etsi.org/deliver/etsi_i_ets/300300_300399/3003921209/01_60/ets_3003921209e01p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ASSIGN | I | 5.4.2 | 1 |
| DEFINE | R | 5.4.3 | 2 |
| DEFINE | I | 5.4.4 | 3 |
| INTERROGATE | R | 5.4.5 | 4 |
| INTERROGATE | I | 5.4.6 | 5 |

Clause 5.2 refers to the ordinary TNCC primitives, not new AP-specific TNCC
primitive names.

## 12-10: Priority call (PC)

Source: [EN 300 392-12-10 V1.2.1 (2004-02)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921210/01.02.01_60/en_3003921210v010201p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| DEFINE | R | 4.2.1 | 1 |
| DEFINE | I | 4.2.2 | 2 |
| ASSIGN | I | 4.2.3 | 3 |
| ASSIGN | Rs | 4.2.4 | 4 |
| INTERROGATE | R | 4.2.5 | 5 |
| INTERROGATE | I | 4.2.6 | 6 |

PRIORITY1/PRIORITY2 in clause 4.3 describe priority carried by TNCC-SETUP, not
additional TNSS wire operations.

## 12-11: Call waiting (CW)

Source: [ETS 300 392-12-11 edition 1 (2000-09)](https://www.etsi.org/deliver/etsi_i_ets/300300_300399/3003921211/01_60/ets_3003921211e01p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ACTIVATE | R | 4.2.1 | 1 |
| ACTIVATE ACK | I | 4.2.2 | 2 |
| DEACTIVATE | R | 4.2.3 | 3 |
| DEACTIVATE ACK | I | 4.2.4 | 4 |
| INFORM 1 | I | 4.2.5 | See clause |
| INFORM 2 | I | 4.2.6 | See clause |
| INVOKE | R | 4.2.7 | See clause |
| INVOCATION FAILURE | I | 4.2.8 | 5 |

## 12-12: Call hold (HOLD)

Source: [EN 300 392-12-12 V1.1.2 (2003-05)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921212/01.01.02_60/en_3003921212v010102p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| INFORM 1 | I | 4.2.1 | See clause |
| INFORM 2 | I | 4.2.2 | See clause |
| INFORM 3 | I | 4.2.3 | See clause |
| INTERROGATE | R | 4.2.4 | 1 |
| INTERROGATE ACK | I | 4.2.5 | 2 |
| INVOKE | R | 4.2.6 | 3 |
| INVOKE | C | 4.2.7 | 4 |
| RETRIEVE | R | 4.2.8 | 5 |
| RETRIEVE | C | 4.2.9 | 6 |

## 12-13: Call completion to busy subscriber (CCBS)

Source: [EN 300 392-12-13 V1.2.1 (2012-03)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921213/01.02.01_60/en_3003921213v010201p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| CALL-INFORMATION-RELEASE | I | 4.2.1 | 1 |
| CALL-INFORMATION-RETENTION | I | 4.2.2 | 2 |
| CANCEL | R | 4.2.3 | 3 |
| CANCEL | C | 4.2.4 | 4 |
| CANCELLED | I | 4.2.5 | 5 |
| FAILED | I | 4.2.6 | 6 |
| LIST-CCBS | R | 4.2.7 | 7 |
| LIST-CCBS | C | 4.2.8 | 8 |
| RECALL | R | 4.2.9 | 9 |
| RECALL-ACCEPTED | R | 4.2.10 | 10 |
| REQUEST | R | 4.2.11 | 11 |
| REQUEST | C | 4.2.12 | 12 |
| USER-B-FREE | I | 4.2.13 | 13 |

Table 4 says "CANCEL response" whereas clause 4.2.4 says "CANCEL confirm".
This table follows the clause heading and records the conflicting caption.

## 12-14: Late entry (LE)

Source: [EN 300 392-12-14 V1.2.1 (2012-03)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921214/01.02.01_60/en_3003921214v010201p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ACKNOWLEDGE LE | I | 4.3.2 | 1 |
| ACKNOWLEDGE LE | Rs | 4.3.3 | See clause |
| BROADCAST LE | I | 4.3.4 | 2 |
| DEFINE | R | 4.3.5 | 3 |
| DEFINE | I | 4.3.6 | 4 |
| INTERROGATE | R | 4.3.7 | 5 |
| INTERROGATE | I | 4.3.8 | 6 |
| PAGING LE | I | 4.3.9 | 7 |
| PAGING LE | Rs | 4.3.10 | See clause |

These application services accompany TNCC-SETUP indication; their existence is
not proof that the full SS-LE management interface is implemented.

## 12-15: Transfer of control

EN 300 392-9 Table 28 names this service. A corresponding published 392-12-15
source was not located in the ETSI EN/TS/ETS delivery directories checked during
this research. **No primitive names, kinds or payloads are invented here.**
This is an explicit catalog gap, not an assertion that the service cannot exist
in another publication or implementation.

## 12-16: Pre-emptive priority call (PPC)

Source: [EN 300 392-12-16 V1.4.1 (2026-07)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921216/01.04.01_60/en_3003921216v010401p.pdf).

| Primitive | Kinds in clause headings | Clause | Table |
| --- | --- | --- | --- |
| DEFINE | R | 4.2.1 | 1 |
| DEFINE | C | 4.2.2 | 2 |
| ASSIGN | I | 4.2.3 | 3 |
| ASSIGN | Rs | 4.2.4 | 4 |
| INTERROGATE | R | 4.2.5 | 5 |
| INTERROGATE | C | 4.2.6 | 6 |
| REMOVE | I | 4.2.7 | 7 |
| REMOVE | Rs | 4.2.8 | 8 |
| WITHDRAW | R | 4.2.9 | 9 |
| WITHDRAW | C | 4.2.10 | 10 |
| IMPENDING-PRE-EMPTION | I | 4.2.11 | 11 |
| USER-PRE-EMPTED | I | 4.2.12 | 12 |

The role lists in 4.2.0 use different kinds for some DEFINE, INTERROGATE, REMOVE
and WITHDRAW entries. Implementers must reconcile the role/procedure text rather
than treating this inventory as an executable schema. Clause 4.3's
PRIORITY1/PRIORITY2 concepts are carried in TNCC-SETUP, not new TNSS operations.

## 12-17: Include call (IC)

Source: [EN 300 392-12-17 V1.1.2 (2002-01)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921217/01.01.02_60/en_3003921217v010102p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| CANCEL | R | 4.2.2 | 1 |
| INFORM | I | 4.2.3 | See clause |
| INVOKE | R, I | 4.2.4 | 2 |
| INVOCATION FAILURE | I | 4.2.5 | 3 |

INFORM serves different affected/other-user roles; that is not two differently
named primitives.

## 12-18 and 12-19: Outgoing/incoming call barring (BOC/BIC)

Sources:
[EN 300 392-12-18 V1.1.1 (2001-08)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921218/01.01.01_60/en_3003921218v010101p.pdf)
and
[EN 300 392-12-19 V1.1.1 (2001-08)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921219/01.01.01_60/en_3003921219v010101p.pdf).

Each has the following names/clauses/tables under its own BOC or BIC prefix:

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| CALL BARRED | I | 4.3.2 | 1 |
| DEFINE | R | 4.3.3 | 2 |
| DEFINE | I | 4.3.4 | 3 |
| DEFINE EXTERNAL | R | 4.3.5 | 4 |
| DEFINE EXTERNAL | I | 4.3.6 | 5 |
| DEFINE USER | I | 4.3.7 | 6 |
| DEFINE EXTERNAL USER | I | 4.3.8 | 7 |
| INTERROGATE | R | 4.3.9 | 8 |
| INTERROGATE | I | 4.3.10 | 9 |

Both list generic NOTIFICATION indication. These are optional services and the
calling/affected/authorized-user role splits differ between BOC and BIC.

## 12-20: Discreet listening (DL)

Source: [EN 300 392-12-20 V1.2.1 (2012-04)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921220/01.02.01_60/en_3003921220v010201p.pdf).

| Primitive | Kinds in clause headings | Clause | Table |
| --- | --- | --- | --- |
| ACTIVATE | R | 4.3.1 | 1 |
| ACTIVATE ACK | I | 4.3.2 | 2 |
| INTERROGATE | R | 4.3.3 | 3 |
| INTERROGATE ACK | Rs | 4.3.4 | 4 |
| CALL-INTRUSION | R | 4.3.5 | 5 |
| FORCED-REL | R | 4.3.6 | 6 |
| FORCED-REL | C | 4.3.6a | 7 |
| INFO-TALKING-ITSI | I | 4.3.7 | 8 |
| INFORM | I | 4.3.8 | 9 |
| INFORM / INFORM ACK | Rs | 4.3.9 | 10 |
| MODIFY | I | 4.3.10 | 11 |
| MONITOR | R | 4.3.11 | 12 |
| MONITORED-CALL-CLEARED | I | 4.3.12 | 13 |
| RELEASE | R | 4.3.13 | 14 |
| TEMPORARY-LEAVE | R | 4.3.14 | 15 |

The service list says ACTIVATE/DESACTIVATE and calls INTERROGATE ACK an
indication; the detailed clause uses response. Table 7's caption says request
where clause 4.3.6a says confirm. These discrepancies are not separate extra
primitives.

## 12-21: Ambience listening (AL)

Source: [EN 300 392-12-21 V1.5.1 (2012-04)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921221/01.05.01_60/en_3003921221v010501p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| INFORMATION | I | 4.3.1 | 1 |
| INTERROGATE | R | 4.3.2 | 2 |
| INTERROGATE | I | 4.3.3 | 3 |
| INVOKE1 | R | 4.3.4 | 4 |
| INVOKE2 | R | 4.3.5 | 5 |
| INVOKE | I | 4.3.6 | See clause |
| INVOKE ACK | R | 4.3.7 | 6 |
| INVOKE1 | I | 4.3.8 | 7 |
| INVOKE2 | I | 4.3.9 | 8 |
| INVOKE3 | R | 4.3.10 | 9 |
| INVOKE3 | I | 4.3.11 | 10 |
| STOP LISTENING | R | 4.3.12 | See clause |

## 12-22: Dynamic group number assignment (DGNA)

Source: [EN 300 392-12-22 V1.7.1 (2026-07)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921222/01.07.01_60/en_3003921222v010701p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| ASSIGN | I | 5.3.1 | 1 |
| ASSIGN | Rs | 5.3.2 | 2 |
| DEASSIGN | I | 5.3.3 | 3 |
| DEASSIGN | Rs | 5.3.4 | 4 |
| DEFINE | I | 5.3.5 | 5 |
| DEFINE | R | 5.3.6 | 6 |
| DELETE | I | 5.3.7 | 7 |
| DELETE | R | 5.3.8 | 8 |
| INTERROGATE GROUP | R | 5.3.9 | 9 |
| INTERROGATE GROUP | I | 5.3.10 | 10 |
| INTERROGATE GROUP MEMBERS | R | 5.3.11 | 11 |
| INTERROGATE GROUP MEMBERS | I | 5.3.12 | 12 |
| INTERROGATE MS GROUPS | I | 5.3.13 | 13 |
| INTERROGATE MS GROUPS | Rs, C | 5.3.14 | 14 |
| INTERROGATE MS GROUPS | R | 5.3.15 | 15 |
| MODIFY | R | 5.3.16 | 16 |
| MODIFY | I | 5.3.17 | 17 |

The authorized-user list says confirm where 5.3.14 says response/confirm. This
service is not equivalent to the implemented standalone TNMM group affiliation
request, even when both result in group-related state.

## 12-23: Call completion on no reply (CCNR)

Source: [EN 300 392-12-23 V1.2.1 (2012-04)](https://www.etsi.org/deliver/etsi_en/300300_300399/3003921223/01.02.01_60/en_3003921223v010201p.pdf).

Clauses 4.2.1-4.2.13 incorporate the matching CCBS clauses by reference,
substituting CCNR for CCBS. The complete primitive list is therefore:

| Primitive | Kinds | Clause |
| --- | --- | --- |
| CALL-INFORMATION-RELEASE | I | 4.2.1 |
| CALL-INFORMATION-RETENTION | I | 4.2.2 |
| CANCEL | R | 4.2.3 |
| CANCEL | C | 4.2.4 |
| CANCELLED | I | 4.2.5 |
| FAILED | I | 4.2.6 |
| LIST-CCNR | R | 4.2.7 |
| LIST-CCNR | C | 4.2.8 |
| RECALL | R | 4.2.9 |
| RECALL-ACCEPTED | R | 4.2.10 |
| REQUEST | R | 4.2.11 |
| REQUEST | C | 4.2.12 |
| USER-B-FREE | I | 4.2.13 |

The source uses "confirmation"; the table above uses the common C abbreviation.
Parameter tables are in the referenced 12-13 clauses, not duplicated in 12-23.

## 12-24: Call retention (CRT)

Source: [ETS 300 392-12-24 edition 1 (2000-09)](https://www.etsi.org/deliver/etsi_i_ets/300300_300399/3003921224/01_60/ets_3003921224e01p.pdf).

| Primitive | Kinds | Clause | Table |
| --- | --- | --- | --- |
| CRT-B | R | 4.2.1 | 1 |
| CRT-F | R | 4.2.2 | 2 |

## Scope and remaining verification

This is a researched name/direction/source inventory for the editions above,
not a claim to have implemented or exhaustively verified every supplementary
service parameter/procedure. Before implementing one, read its full parameter
and role conditions and reconcile the explicitly flagged discrepancies.
Transfer of control (12-15) remains unlocated. Stage-1/stage-2 service descriptions,
older TS twins and DMO repeater/gateway extensions have not been treated as
additional implemented TNSS messages.
