# SQLite relationship graphs

These graphs cover all 38 application tables and every declared foreign key
in storage format 4. They are split into five panels so the actual programming
fields remain readable.

An arrow points from the referencing table to its parent. Its label maps child
columns to parent columns. Nodes show selected real columns and SQLite types;
the [full schema reference](SQLITE_SCHEMA.md) gives every column, constraint,
index and migration rule. Repeated nodes name the same table, not a copy.

The schema-documentation test checks table coverage, displayed columns/types
and the complete foreign-key mapping against the actual SQLite definition.

## Saved versions, subscriber and validation

Version headers hold save-retry metadata. Station state holds the one activation
operation. There are no separate `commits` or `applies` tables.

<!-- sqlite-graph:versions:start -->
```mermaid
flowchart LR
    codeplugs["codeplugs<br/>revision_id : TEXT<br/>id : TEXT<br/>home_network : TEXT<br/>home_display_enabled : INTEGER<br/>home_display_pid : INTEGER"]
    networks["networks<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>mcc : INTEGER<br/>mnc : INTEGER<br/>display_order : INTEGER"]
    radio_seeds["radio_seeds<br/>revision_id : TEXT<br/>initial_downlink_hz : REAL<br/>initial_uplink_hz : REAL<br/>band : INTEGER<br/>main_carrier : INTEGER"]
    revisions["revisions<br/>id : TEXT<br/>ordinal : INTEGER<br/>parent : TEXT<br/>model_version : INTEGER<br/>submission_key : TEXT"]
    station_head["station_head<br/>singleton : INTEGER<br/>saved : TEXT<br/>boot_selected : TEXT<br/>last_good : TEXT<br/>operation_revision : TEXT"]
    subscribers["subscribers<br/>revision_id : TEXT<br/>issi : INTEGER<br/>subscriber_class : INTEGER<br/>class_of_ms : INTEGER"]
    target_gain_limits["target_gain_limits<br/>revision_id : TEXT<br/>name : TEXT<br/>minimum : REAL<br/>maximum : REAL"]
    target_profiles["target_profiles<br/>revision_id : TEXT<br/>target_id : TEXT<br/>max_scan_candidates : INTEGER<br/>max_initial_groups : INTEGER<br/>min_frequency_hz : INTEGER<br/>max_frequency_hz : INTEGER"]
    target_sample_rates["target_sample_rates<br/>revision_id : TEXT<br/>position : INTEGER<br/>rate : INTEGER"]
    codeplugs -->|"revision_id,home_network -> revision_id,id"| networks
    codeplugs -->|"revision_id -> id"| revisions
    radio_seeds -->|"revision_id -> id"| revisions
    revisions -->|"parent -> id"| revisions
    station_head -->|"boot_selected -> id"| revisions
    station_head -->|"last_good -> id"| revisions
    station_head -->|"operation_revision -> id"| revisions
    station_head -->|"saved -> id"| revisions
    subscribers -->|"revision_id -> id"| revisions
    target_gain_limits -->|"revision_id -> revision_id"| target_profiles
    target_profiles -->|"revision_id -> id"| revisions
    target_sample_rates -->|"revision_id -> revision_id"| target_profiles
```
<!-- sqlite-graph:versions:end -->

## Networks, duplex and acquisition

Network and list references include `revision_id`, so one saved version cannot
accidentally point into another. Frequency entries and offsets are rows,
not arrays stored as JSON.

<!-- sqlite-graph:acquisition:start -->
```mermaid
flowchart LR
    acquisition["acquisition<br/>revision_id : TEXT<br/>position : INTEGER<br/>list_id : TEXT"]
    carrier_hints["carrier_hints<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>band : INTEGER<br/>carrier : INTEGER<br/>offset_hz : INTEGER<br/>rx_only_hint : INTEGER"]
    frequency_entries["frequency_entries<br/>revision_id : TEXT<br/>list_id : TEXT<br/>position : INTEGER<br/>hz : INTEGER"]
    frequency_lists["frequency_lists<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>kind : TEXT<br/>dwell_ms_hint : INTEGER"]
    frequency_offsets["frequency_offsets<br/>revision_id : TEXT<br/>list_id : TEXT<br/>position : INTEGER<br/>hz : INTEGER"]
    frequency_ranges["frequency_ranges<br/>revision_id : TEXT<br/>list_id : TEXT<br/>band : INTEGER<br/>start_carrier : INTEGER<br/>stop_carrier : INTEGER<br/>step : INTEGER"]
    network_duplex["network_duplex<br/>revision_id : TEXT<br/>network_id : TEXT<br/>idx : INTEGER<br/>hz : INTEGER"]
    networks["networks<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>mcc : INTEGER<br/>mnc : INTEGER<br/>display_order : INTEGER"]
    revisions["revisions<br/>id : TEXT<br/>ordinal : INTEGER<br/>parent : TEXT<br/>model_version : INTEGER<br/>submission_key : TEXT"]
    acquisition -->|"revision_id,list_id -> revision_id,id"| frequency_lists
    acquisition -->|"revision_id -> id"| revisions
    carrier_hints -->|"revision_id -> id"| revisions
    frequency_entries -->|"revision_id,list_id -> revision_id,id"| frequency_lists
    frequency_lists -->|"revision_id -> id"| revisions
    frequency_offsets -->|"revision_id,list_id -> revision_id,list_id"| frequency_ranges
    frequency_ranges -->|"revision_id,list_id -> revision_id,id"| frequency_lists
    network_duplex -->|"revision_id,network_id -> revision_id,id"| networks
    networks -->|"revision_id -> id"| revisions
```
<!-- sqlite-graph:acquisition:end -->

## Groups, scanlists and startup

Talkgroups refer to optional folders. Scanlists and startup lists refer to
version-local objects through relation tables. A gateway belongs to programming;
shared contacts do not.

<!-- sqlite-graph:groups:start -->
```mermaid
flowchart LR
    folders["folders<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>display_order : INTEGER"]
    gateways["gateways<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>issi : INTEGER<br/>prefix : TEXT"]
    revisions["revisions<br/>id : TEXT<br/>ordinal : INTEGER<br/>parent : TEXT<br/>model_version : INTEGER<br/>submission_key : TEXT"]
    scan_members["scan_members<br/>revision_id : TEXT<br/>scanlist_id : TEXT<br/>position : INTEGER<br/>talkgroup_id : TEXT"]
    scanlists["scanlists<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>display_order : INTEGER"]
    startup["startup<br/>revision_id : TEXT<br/>mode : TEXT<br/>talkgroup_id : TEXT<br/>folder_id : TEXT<br/>scanlist_id : TEXT"]
    startup_groups["startup_groups<br/>revision_id : TEXT<br/>position : INTEGER<br/>talkgroup_id : TEXT"]
    startup_raw["startup_raw<br/>revision_id : TEXT<br/>position : INTEGER<br/>gssi : INTEGER"]
    startup_scanlists["startup_scanlists<br/>revision_id : TEXT<br/>position : INTEGER<br/>scanlist_id : TEXT"]
    talkgroups["talkgroups<br/>revision_id : TEXT<br/>id : TEXT<br/>name : TEXT<br/>gssi : INTEGER<br/>folder_id : TEXT<br/>class_hint : INTEGER"]
    folders -->|"revision_id -> id"| revisions
    gateways -->|"revision_id -> id"| revisions
    scan_members -->|"revision_id,scanlist_id -> revision_id,id"| scanlists
    scan_members -->|"revision_id,talkgroup_id -> revision_id,id"| talkgroups
    scanlists -->|"revision_id -> id"| revisions
    startup -->|"revision_id,folder_id -> revision_id,id"| folders
    startup -->|"revision_id -> id"| revisions
    startup -->|"revision_id,scanlist_id -> revision_id,id"| scanlists
    startup -->|"revision_id,talkgroup_id -> revision_id,id"| talkgroups
    startup_groups -->|"revision_id -> id"| revisions
    startup_groups -->|"revision_id,talkgroup_id -> revision_id,id"| talkgroups
    startup_raw -->|"revision_id -> id"| revisions
    startup_scanlists -->|"revision_id -> id"| revisions
    startup_scanlists -->|"revision_id,scanlist_id -> revision_id,id"| scanlists
    talkgroups -->|"revision_id,folder_id -> revision_id,id"| folders
    talkgroups -->|"revision_id -> id"| revisions
```
<!-- sqlite-graph:groups:end -->

## Messages, calls and history

The outbox and send attempts reference message records. Calls, gaps, change
events and store identity have their own rows. Message payloads are binary.
Full-range unsigned clock/handle/count scalars use the documented eight-byte
big-endian encoding, not JSON objects.

<!-- sqlite-graph:history:start -->
```mermaid
flowchart LR
    attempts["attempts<br/>id : TEXT<br/>message_id : TEXT<br/>state : TEXT<br/>local_handle : BLOB<br/>local_admission : INTEGER<br/>remote_reference : INTEGER<br/>remote_peer : INTEGER<br/>remote_protocol : INTEGER<br/>local_result : TEXT<br/>remote_report : TEXT"]
    calls["calls<br/>id : TEXT<br/>kind : TEXT<br/>peer : INTEGER<br/>group_id : INTEGER<br/>started_utc_ms : INTEGER<br/>ended_utc_ms : INTEGER<br/>end_reason : TEXT"]
    identity["identity<br/>singleton : INTEGER<br/>store_id : TEXT<br/>recovery_epoch : TEXT<br/>journal_floor : INTEGER<br/>submission_epoch : TEXT"]
    journal["journal<br/>sequence : INTEGER<br/>entity : TEXT<br/>id : TEXT<br/>version : INTEGER<br/>mutation : TEXT"]
    messages["messages<br/>id : TEXT<br/>sequence : INTEGER<br/>version : INTEGER<br/>kind : TEXT<br/>peer : INTEGER<br/>destination : INTEGER<br/>delivery_report_request : INTEGER<br/>payload : BLOB<br/>bit_length : INTEGER<br/>is_read : INTEGER<br/>deleted : INTEGER"]
    outbox["outbox<br/>message_id : TEXT<br/>submission_epoch : TEXT<br/>submission_key : TEXT<br/>state : TEXT<br/>updated_utc_ms : INTEGER"]
    recording_gaps["recording_gaps<br/>id : TEXT<br/>started_utc_ms : INTEGER<br/>ended_utc_ms : INTEGER<br/>known_dropped : BLOB<br/>unknown_tail : INTEGER<br/>reason : TEXT"]
    read_reports["read_reports<br/>message_id : TEXT<br/>destination : INTEGER<br/>protocol_id : INTEGER<br/>reference : INTEGER<br/>state : TEXT<br/>engine_generation : TEXT<br/>local_handle : BLOB<br/>reason : TEXT"]
    sds_reference_guards["sds_reference_guards<br/>peer : INTEGER<br/>reference : INTEGER"]
    attempts -->|"message_id -> message_id"| outbox
    outbox -->|"message_id -> id"| messages
    read_reports -->|"message_id -> id"| messages
```
<!-- sqlite-graph:history:end -->

## Shared contacts and operator choices

Contacts have no programming-version owner. The two ordered operator lists
belong to the one operator-state row.

<!-- sqlite-graph:operator:start -->
```mermaid
flowchart LR
    address_book["address_book<br/>id : TEXT<br/>version : INTEGER<br/>name : TEXT<br/>callsign : TEXT<br/>target_kind : TEXT<br/>issi : INTEGER<br/>gateway_id : TEXT<br/>number : TEXT"]
    operator_manual_talkgroups["operator_manual_talkgroups<br/>singleton : INTEGER<br/>position : INTEGER<br/>talkgroup_id : TEXT"]
    operator_scanlists["operator_scanlists<br/>singleton : INTEGER<br/>position : INTEGER<br/>scanlist_id : TEXT"]
    operator_state["operator_state<br/>singleton : INTEGER<br/>version : INTEGER<br/>selected_talkgroup : TEXT<br/>selected_contact : TEXT<br/>selected_folder : TEXT<br/>selection_mode : TEXT"]
    operator_manual_talkgroups -->|"singleton -> singleton"| operator_state
    operator_scanlists -->|"singleton -> singleton"| operator_state
```
<!-- sqlite-graph:operator:end -->

## References that are deliberately not foreign keys

- An external contact's `gateway_id` is checked against applicable programming.
  Removing a gateway leaves the contact intact and reports `route_unavailable`.
- Remembered operator group/folder/scanlist IDs are validated against applicable
  programming, not tied to one saved version. Missing choices are handled
  explicitly rather than silently changed by a database cascade.
- The change journal's entity/ID pair can identify different kinds of records
  and must survive deletion of the referenced row.

These application references are not drawn as SQL foreign keys. SQLite's
internal `sqlite_sequence` table and implicit unique indexes are also omitted;
they are covered in the full schema reference.
