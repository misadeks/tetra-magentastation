CREATE TABLE revisions (
    id TEXT PRIMARY KEY,
    ordinal INTEGER NOT NULL UNIQUE CHECK(ordinal>0),
    parent TEXT REFERENCES revisions(id) ON DELETE SET NULL,
    model_version INTEGER NOT NULL CHECK(model_version=2),
    submission_key TEXT UNIQUE,
    payload_digest TEXT,
    base_id TEXT,
    CHECK((submission_key IS NULL AND payload_digest IS NULL AND base_id IS NULL) OR
          (submission_key IS NOT NULL AND payload_digest IS NOT NULL AND base_id IS NOT NULL))
) STRICT;
CREATE TABLE station_head (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    saved TEXT NOT NULL REFERENCES revisions(id),
    boot_selected TEXT NOT NULL REFERENCES revisions(id),
    last_good TEXT REFERENCES revisions(id),
    operation_id TEXT,
    operation_revision TEXT REFERENCES revisions(id),
    operation_initialized INTEGER NOT NULL DEFAULT 0 CHECK(operation_initialized IN (0,1)),
    CHECK((operation_id IS NULL AND operation_revision IS NULL AND operation_initialized=0) OR
          (operation_id IS NOT NULL AND operation_revision IS NOT NULL))
) STRICT;
CREATE TABLE codeplugs (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    home_network TEXT NOT NULL,
    home_display_enabled INTEGER CHECK(home_display_enabled IN (0,1)),
    home_display_pid INTEGER CHECK(home_display_pid BETWEEN 0 AND 255),
    CHECK((home_display_enabled IS NULL)=(home_display_pid IS NULL)),
    FOREIGN KEY(revision_id,home_network) REFERENCES networks(revision_id,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE subscribers (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    issi INTEGER NOT NULL CHECK(issi BETWEEN 1 AND 16777215),
    subscriber_class INTEGER NOT NULL CHECK(subscriber_class BETWEEN 1 AND 16),
    class_of_ms INTEGER NOT NULL CHECK(class_of_ms BETWEEN 0 AND 16777215),
    initial_class_of_ms INTEGER NOT NULL CHECK(initial_class_of_ms IN (0,1)),
    initial_ssi INTEGER NOT NULL CHECK(initial_ssi IN (0,1)),
    initial_mni INTEGER NOT NULL CHECK(initial_mni IN (0,1)),
    initial_groups INTEGER NOT NULL CHECK(initial_groups IN (0,1)),
    request_to_append_la INTEGER NOT NULL CHECK(request_to_append_la IN (0,1)),
    energy_saving_mode INTEGER CHECK(energy_saving_mode BETWEEN 0 AND 7)
) STRICT;
CREATE TABLE radio_seeds (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    initial_downlink_hz REAL CHECK(initial_downlink_hz>0),
    initial_uplink_hz REAL CHECK(initial_uplink_hz>0),
    main_carrier INTEGER NOT NULL CHECK(main_carrier BETWEEN 0 AND 3999),
    band INTEGER NOT NULL CHECK(band BETWEEN 0 AND 8),
    offset_hz INTEGER NOT NULL CHECK(offset_hz IN (0,6250,-6250,12500)),
    duplex_index INTEGER NOT NULL CHECK(duplex_index BETWEEN 0 AND 7),
    custom_duplex_spacing INTEGER CHECK(custom_duplex_spacing BETWEEN 0 AND 4294967295),
    reverse_operation INTEGER NOT NULL CHECK(reverse_operation IN (0,1)),
    location_area INTEGER NOT NULL CHECK(location_area BETWEEN 0 AND 16383),
    colour_code INTEGER NOT NULL CHECK(colour_code BETWEEN 0 AND 63)
) STRICT;
CREATE TABLE target_profiles (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    target_id TEXT NOT NULL,
    max_scan_candidates INTEGER NOT NULL CHECK(max_scan_candidates BETWEEN 1 AND 256),
    max_initial_groups INTEGER NOT NULL CHECK(max_initial_groups BETWEEN 1 AND 63),
    min_frequency_hz INTEGER NOT NULL CHECK(min_frequency_hz>0),
    max_frequency_hz INTEGER NOT NULL CHECK(max_frequency_hz BETWEEN min_frequency_hz AND 4294967295)
) STRICT;
CREATE TABLE target_sample_rates (
    revision_id TEXT NOT NULL REFERENCES target_profiles(revision_id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0),
    rate INTEGER NOT NULL CHECK(rate BETWEEN 1 AND 4294967295),
    PRIMARY KEY(revision_id,position)
) STRICT;
CREATE TABLE target_gain_limits (
    revision_id TEXT NOT NULL REFERENCES target_profiles(revision_id) ON DELETE CASCADE,
    name TEXT NOT NULL, minimum REAL NOT NULL, maximum REAL NOT NULL CHECK(maximum>=minimum),
    PRIMARY KEY(revision_id,name)
) STRICT;
CREATE TABLE networks (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0), name TEXT,
    display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    mcc INTEGER NOT NULL CHECK(mcc BETWEEN 0 AND 1023),
    mnc INTEGER NOT NULL CHECK(mnc BETWEEN 0 AND 16383),
    priority_hint INTEGER NOT NULL CHECK(priority_hint BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position), UNIQUE(revision_id,mcc,mnc)
) STRICT;
CREATE TABLE network_duplex (
    revision_id TEXT NOT NULL, network_id TEXT NOT NULL,
    idx INTEGER NOT NULL CHECK(idx BETWEEN 0 AND 7), hz INTEGER NOT NULL CHECK(hz BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,network_id,idx),
    FOREIGN KEY(revision_id,network_id) REFERENCES networks(revision_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE folders (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE talkgroups (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    gssi INTEGER NOT NULL CHECK(gssi BETWEEN 1 AND 16777215),
    folder_id TEXT, class_hint INTEGER CHECK(class_hint BETWEEN 0 AND 7),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position), UNIQUE(revision_id,gssi),
    FOREIGN KEY(revision_id,folder_id) REFERENCES folders(revision_id,id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE frequency_lists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    dwell_ms_hint INTEGER NOT NULL CHECK(dwell_ms_hint BETWEEN 1 AND 4294967295),
    kind TEXT NOT NULL CHECK(kind IN ('list','range')),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE frequency_entries (
    revision_id TEXT NOT NULL, list_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK(position>=0), hz INTEGER NOT NULL CHECK(hz BETWEEN 1 AND 4294967295),
    PRIMARY KEY(revision_id,list_id,position),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_lists(revision_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE frequency_ranges (
    revision_id TEXT NOT NULL, list_id TEXT NOT NULL,
    band INTEGER NOT NULL CHECK(band BETWEEN 0 AND 8),
    start_carrier INTEGER NOT NULL CHECK(start_carrier BETWEEN 0 AND 3999),
    stop_carrier INTEGER NOT NULL CHECK(stop_carrier BETWEEN start_carrier+1 AND 3999),
    step INTEGER NOT NULL CHECK(step BETWEEN 1 AND 65535),
    PRIMARY KEY(revision_id,list_id),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_lists(revision_id,id) ON DELETE CASCADE
) STRICT;
CREATE TABLE frequency_offsets (
    revision_id TEXT NOT NULL, list_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK(position>=0), hz INTEGER NOT NULL CHECK(hz IN (0,6250,-6250,12500)),
    PRIMARY KEY(revision_id,list_id,position),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_ranges(revision_id,list_id) ON DELETE CASCADE
) STRICT;
CREATE TABLE acquisition (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), list_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,list_id),
    FOREIGN KEY(revision_id,list_id) REFERENCES frequency_lists(revision_id,id)
) STRICT;
CREATE TABLE scanlists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE scan_members (
    revision_id TEXT NOT NULL, scanlist_id TEXT NOT NULL,
    position INTEGER NOT NULL CHECK(position>=0), talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,scanlist_id,position), UNIQUE(revision_id,scanlist_id,talkgroup_id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id) ON DELETE CASCADE,
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id)
) STRICT;
CREATE TABLE startup (
    revision_id TEXT PRIMARY KEY REFERENCES revisions(id) ON DELETE CASCADE,
    mode TEXT NOT NULL CHECK(mode IN ('programmed','last_valid')),
    talkgroup_id TEXT, folder_id TEXT, scanlist_id TEXT,
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id),
    FOREIGN KEY(revision_id,folder_id) REFERENCES folders(revision_id,id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id)
) STRICT;
CREATE TABLE startup_groups (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,talkgroup_id),
    FOREIGN KEY(revision_id,talkgroup_id) REFERENCES talkgroups(revision_id,id)
) STRICT;
CREATE TABLE startup_raw (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), gssi INTEGER NOT NULL CHECK(gssi BETWEEN 0 AND 16777215),
    PRIMARY KEY(revision_id,position)
) STRICT;
CREATE TABLE startup_scanlists (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK(position>=0), scanlist_id TEXT NOT NULL,
    PRIMARY KEY(revision_id,position), UNIQUE(revision_id,scanlist_id),
    FOREIGN KEY(revision_id,scanlist_id) REFERENCES scanlists(revision_id,id)
) STRICT;
CREATE TABLE gateways (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    issi INTEGER NOT NULL CHECK(issi BETWEEN 1 AND 16777215), prefix TEXT,
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE carrier_hints (
    revision_id TEXT NOT NULL REFERENCES revisions(id) ON DELETE CASCADE,
    id TEXT NOT NULL, position INTEGER NOT NULL CHECK(position>=0),
    name TEXT NOT NULL, display_order INTEGER NOT NULL CHECK(display_order BETWEEN 0 AND 4294967295),
    band INTEGER NOT NULL CHECK(band BETWEEN 0 AND 8), carrier INTEGER NOT NULL CHECK(carrier BETWEEN 0 AND 3999),
    offset_hz INTEGER NOT NULL CHECK(offset_hz IN (0,6250,-6250,12500)),
    colour_code INTEGER CHECK(colour_code BETWEEN 0 AND 63),
    duplex_index INTEGER CHECK(duplex_index BETWEEN 0 AND 7),
    custom_duplex_spacing INTEGER CHECK(custom_duplex_spacing BETWEEN 0 AND 4294967295),
    rx_only_hint INTEGER NOT NULL CHECK(rx_only_hint IN (0,1)),
    PRIMARY KEY(revision_id,id), UNIQUE(revision_id,position)
) STRICT;
CREATE TABLE identity (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    store_id TEXT NOT NULL,
    recovery_epoch TEXT NOT NULL,
    journal_floor INTEGER NOT NULL DEFAULT 0 CHECK(journal_floor>=0),
    submission_epoch TEXT NOT NULL
) STRICT;
CREATE TABLE journal (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    entity TEXT NOT NULL CHECK(entity IN ('message','call','operator','gap','contact')),
    id TEXT NOT NULL,
    version INTEGER NOT NULL CHECK(version>0),
    mutation TEXT NOT NULL CHECK(mutation IN ('upsert','delete'))
) STRICT;
CREATE TABLE messages (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    version INTEGER NOT NULL CHECK(version>0),
    direction TEXT NOT NULL CHECK(direction IN ('incoming','outgoing')),
    kind TEXT CHECK(kind IN ('unspecified','unitdata','status','sds_tl','unmatched_tlsds_report')),
    peer INTEGER CHECK(peer BETWEEN 0 AND 16777215),
    destination INTEGER CHECK(destination BETWEEN 0 AND 16777215),
    is_group INTEGER CHECK(is_group IN (0,1)),
    mcc INTEGER CHECK(mcc BETWEEN 0 AND 1023),
    mnc INTEGER CHECK(mnc BETWEEN 0 AND 16383),
    pid INTEGER CHECK(pid BETWEEN 0 AND 255),
    sds_reference INTEGER CHECK(sds_reference BETWEEN 0 AND 255),
    report_status INTEGER CHECK(report_status BETWEEN 0 AND 255),
    delivery_report_request INTEGER CHECK(delivery_report_request IS NULL OR
        (delivery_report_request BETWEEN 0 AND 3 AND kind='sds_tl' AND deleted=0)),
    payload BLOB,
    bit_length INTEGER CHECK(bit_length BETWEEN 0 AND 2047),
    observed_boot_id TEXT,
    observed_monotonic_ms BLOB CHECK(observed_monotonic_ms IS NULL OR length(observed_monotonic_ms)=8),
    observed_utc_ms INTEGER,
    observed_clock_quality TEXT CHECK(observed_clock_quality IN ('unknown','estimated','synchronized')),
    is_read INTEGER NOT NULL CHECK(is_read IN (0,1)),
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)),
    CHECK((deleted=0 AND kind IS NOT NULL AND is_group IS NOT NULL AND payload IS NOT NULL
           AND bit_length IS NOT NULL AND length(payload)=(bit_length+7)/8
           AND observed_boot_id IS NOT NULL AND observed_monotonic_ms IS NOT NULL
           AND observed_clock_quality IS NOT NULL
           AND ((observed_clock_quality='unknown' AND observed_utc_ms IS NULL)
                OR (observed_clock_quality<>'unknown' AND observed_utc_ms IS NOT NULL)))
       OR (deleted=1 AND kind IS NULL AND peer IS NULL AND destination IS NULL AND is_group IS NULL
           AND mcc IS NULL AND mnc IS NULL AND pid IS NULL AND sds_reference IS NULL AND report_status IS NULL
           AND payload IS NULL AND bit_length IS NULL AND observed_boot_id IS NULL
           AND observed_monotonic_ms IS NULL AND observed_utc_ms IS NULL AND observed_clock_quality IS NULL)),
    CHECK(sds_reference IS NULL OR kind IN ('sds_tl','unmatched_tlsds_report')),
    CHECK(report_status IS NULL OR kind='unmatched_tlsds_report')
) STRICT;
CREATE TABLE outbox (
    message_id TEXT PRIMARY KEY REFERENCES messages(id),
    submission_epoch TEXT NOT NULL,
    submission_key TEXT NOT NULL,
    payload_digest TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('queued','dispatching','admitted','local_result','remote_report','unknown','cancelled','admission_rejected')),
    updated_boot_id TEXT NOT NULL,
    updated_monotonic_ms BLOB NOT NULL CHECK(length(updated_monotonic_ms)=8),
    updated_utc_ms INTEGER,
    updated_clock_quality TEXT NOT NULL CHECK(updated_clock_quality IN ('unknown','estimated','synchronized')),
    UNIQUE(submission_epoch,submission_key),
    CHECK((updated_clock_quality='unknown' AND updated_utc_ms IS NULL)
       OR (updated_clock_quality<>'unknown' AND updated_utc_ms IS NOT NULL))
) STRICT;
CREATE TABLE read_reports (
    message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    destination INTEGER NOT NULL CHECK(destination BETWEEN 1 AND 16777215),
    protocol_id INTEGER NOT NULL CHECK(protocol_id BETWEEN 128 AND 255),
    reference INTEGER NOT NULL CHECK(reference BETWEEN 0 AND 255),
    state TEXT NOT NULL CHECK(state IN ('queued','dispatching','admitted','unknown','admission_rejected')),
    engine_generation TEXT,
    local_handle BLOB CHECK(local_handle IS NULL OR length(local_handle)=8),
    reason TEXT,
    CHECK(state<>'admitted' OR (engine_generation IS NOT NULL AND local_handle IS NOT NULL))
) STRICT;
CREATE TABLE sds_reference_guards (
    peer INTEGER NOT NULL CHECK(peer BETWEEN 0 AND 16777215),
    reference INTEGER NOT NULL CHECK(reference BETWEEN 0 AND 255),
    PRIMARY KEY(peer,reference)
) STRICT;
CREATE TABLE attempts (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    message_id TEXT NOT NULL REFERENCES outbox(message_id),
    state TEXT NOT NULL CHECK(state IN ('queued','dispatching','admitted','local_result','remote_report','unknown','cancelled','admission_rejected')),
    observed_boot_id TEXT NOT NULL,
    observed_monotonic_ms BLOB NOT NULL CHECK(length(observed_monotonic_ms)=8),
    observed_utc_ms INTEGER,
    observed_clock_quality TEXT NOT NULL CHECK(observed_clock_quality IN ('unknown','estimated','synchronized')),
    engine_generation TEXT NOT NULL,
    local_handle BLOB CHECK(local_handle IS NULL OR length(local_handle)=8),
    local_admission INTEGER CHECK(local_admission IN (0,1)),
    admission_reason TEXT,
    uncertainty_reason TEXT,
    remote_reference INTEGER CHECK(remote_reference BETWEEN 0 AND 255),
    remote_peer INTEGER CHECK(remote_peer BETWEEN 1 AND 16777215),
    remote_protocol INTEGER CHECK(remote_protocol BETWEEN 0 AND 255),
    local_result TEXT CHECK(local_result IN ('success','failure','delayed','unknown')),
    remote_report TEXT CHECK(remote_report IN ('delivered','read','rejected')),
    CHECK((observed_clock_quality='unknown' AND observed_utc_ms IS NULL)
       OR (observed_clock_quality<>'unknown' AND observed_utc_ms IS NOT NULL))
) STRICT;
CREATE TABLE calls (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    version INTEGER NOT NULL CHECK(version>0),
    direction TEXT CHECK(direction IN ('incoming','outgoing')),
    kind TEXT CHECK(kind IN ('group','private','external','unknown')),
    peer INTEGER CHECK(peer BETWEEN 0 AND 16777215),
    group_id INTEGER CHECK(group_id BETWEEN 0 AND 16777215),
    started_boot_id TEXT,
    started_monotonic_ms BLOB CHECK(started_monotonic_ms IS NULL OR length(started_monotonic_ms)=8),
    started_utc_ms INTEGER,
    started_clock_quality TEXT CHECK(started_clock_quality IN ('unknown','estimated','synchronized')),
    connected_boot_id TEXT,
    connected_monotonic_ms BLOB CHECK(connected_monotonic_ms IS NULL OR length(connected_monotonic_ms)=8),
    connected_utc_ms INTEGER,
    connected_clock_quality TEXT CHECK(connected_clock_quality IN ('unknown','estimated','synchronized')),
    ended_boot_id TEXT,
    ended_monotonic_ms BLOB CHECK(ended_monotonic_ms IS NULL OR length(ended_monotonic_ms)=8),
    ended_utc_ms INTEGER,
    ended_clock_quality TEXT CHECK(ended_clock_quality IN ('unknown','estimated','synchronized')),
    end_reason TEXT,
    interrupted INTEGER CHECK(interrupted IN (0,1)),
    live_call_id INTEGER CHECK(live_call_id BETWEEN 0 AND 65535),
    engine_generation TEXT,
    deleted INTEGER NOT NULL DEFAULT 0 CHECK(deleted IN (0,1)),
    CHECK((deleted=0 AND direction IS NOT NULL AND kind IS NOT NULL AND interrupted IS NOT NULL
           AND started_boot_id IS NOT NULL AND started_monotonic_ms IS NOT NULL AND started_clock_quality IS NOT NULL
           AND ((started_clock_quality='unknown' AND started_utc_ms IS NULL)
                OR (started_clock_quality<>'unknown' AND started_utc_ms IS NOT NULL)))
       OR (deleted=1 AND direction IS NULL AND kind IS NULL AND peer IS NULL AND group_id IS NULL
           AND started_boot_id IS NULL AND started_monotonic_ms IS NULL AND started_utc_ms IS NULL AND started_clock_quality IS NULL
           AND connected_boot_id IS NULL AND connected_monotonic_ms IS NULL AND connected_utc_ms IS NULL AND connected_clock_quality IS NULL
           AND ended_boot_id IS NULL AND ended_monotonic_ms IS NULL AND ended_utc_ms IS NULL AND ended_clock_quality IS NULL
           AND end_reason IS NULL AND interrupted IS NULL AND live_call_id IS NULL AND engine_generation IS NULL)),
    CHECK((connected_boot_id IS NULL AND connected_monotonic_ms IS NULL AND connected_utc_ms IS NULL AND connected_clock_quality IS NULL)
       OR (connected_boot_id IS NOT NULL AND connected_monotonic_ms IS NOT NULL AND connected_clock_quality IS NOT NULL
           AND ((connected_clock_quality='unknown' AND connected_utc_ms IS NULL)
                OR (connected_clock_quality<>'unknown' AND connected_utc_ms IS NOT NULL)))),
    CHECK((ended_boot_id IS NULL AND ended_monotonic_ms IS NULL AND ended_utc_ms IS NULL AND ended_clock_quality IS NULL)
       OR (ended_boot_id IS NOT NULL AND ended_monotonic_ms IS NOT NULL AND ended_clock_quality IS NOT NULL
           AND ((ended_clock_quality='unknown' AND ended_utc_ms IS NULL)
                OR (ended_clock_quality<>'unknown' AND ended_utc_ms IS NOT NULL))))
) STRICT;
CREATE TABLE address_book (
    id TEXT PRIMARY KEY,
    version INTEGER NOT NULL CHECK(version>0),
    name TEXT NOT NULL,
    callsign TEXT,
    target_kind TEXT NOT NULL CHECK(target_kind IN ('issi','external')),
    issi INTEGER CHECK(issi BETWEEN 1 AND 16777215),
    gateway_id TEXT,
    number TEXT,
    CHECK((target_kind='issi' AND issi IS NOT NULL AND gateway_id IS NULL AND number IS NULL)
        OR (target_kind='external' AND issi IS NULL AND gateway_id IS NOT NULL AND number IS NOT NULL))
) STRICT;
CREATE TABLE operator_state (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    version INTEGER NOT NULL CHECK(version>0),
    selected_talkgroup TEXT,
    selected_contact TEXT,
    selected_folder TEXT,
    selection_mode TEXT NOT NULL CHECK(selection_mode IN ('automatic','manual')),
    CHECK(selected_talkgroup IS NULL OR selected_contact IS NULL)
) STRICT;
CREATE TABLE operator_scanlists (
    singleton INTEGER NOT NULL REFERENCES operator_state(singleton) ON DELETE CASCADE CHECK(singleton=1),
    position INTEGER NOT NULL CHECK(position>=0),
    scanlist_id TEXT NOT NULL,
    PRIMARY KEY(singleton,position),
    UNIQUE(singleton,scanlist_id)
) STRICT;
CREATE TABLE operator_manual_talkgroups (
    singleton INTEGER NOT NULL REFERENCES operator_state(singleton) ON DELETE CASCADE CHECK(singleton=1),
    position INTEGER NOT NULL CHECK(position>=0),
    talkgroup_id TEXT NOT NULL,
    PRIMARY KEY(singleton,position),
    UNIQUE(singleton,talkgroup_id)
) STRICT;
CREATE TABLE recording_gaps (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT CHECK(sequence>0),
    id TEXT NOT NULL UNIQUE,
    started_boot_id TEXT NOT NULL,
    started_monotonic_ms BLOB NOT NULL CHECK(length(started_monotonic_ms)=8),
    started_utc_ms INTEGER,
    started_clock_quality TEXT NOT NULL CHECK(started_clock_quality IN ('unknown','estimated','synchronized')),
    ended_boot_id TEXT,
    ended_monotonic_ms BLOB CHECK(ended_monotonic_ms IS NULL OR length(ended_monotonic_ms)=8),
    ended_utc_ms INTEGER,
    ended_clock_quality TEXT CHECK(ended_clock_quality IN ('unknown','estimated','synchronized')),
    known_dropped BLOB CHECK(known_dropped IS NULL OR length(known_dropped)=8),
    unknown_tail INTEGER NOT NULL CHECK(unknown_tail IN (0,1)),
    reason TEXT NOT NULL,
    CHECK(unknown_tail=1 OR known_dropped IS NOT NULL),
    CHECK((started_clock_quality='unknown' AND started_utc_ms IS NULL)
       OR (started_clock_quality<>'unknown' AND started_utc_ms IS NOT NULL)),
    CHECK((ended_boot_id IS NULL AND ended_monotonic_ms IS NULL AND ended_utc_ms IS NULL AND ended_clock_quality IS NULL)
       OR (ended_boot_id IS NOT NULL AND ended_monotonic_ms IS NOT NULL AND ended_clock_quality IS NOT NULL
           AND ((ended_clock_quality='unknown' AND ended_utc_ms IS NULL)
                OR (ended_clock_quality<>'unknown' AND ended_utc_ms IS NOT NULL))))
) STRICT;
CREATE INDEX journal_entity_id ON journal(entity,id);
CREATE INDEX message_page ON messages(sequence,id);
CREATE INDEX call_page ON calls(sequence,id);
CREATE INDEX attempt_message_sequence ON attempts(message_id,sequence);
CREATE INDEX attempt_remote_reference ON attempts(engine_generation,remote_reference);
CREATE INDEX attempt_report_reference ON attempts(remote_peer,remote_reference);
CREATE INDEX read_report_queue ON read_reports(state,message_id);
PRAGMA user_version=4;
