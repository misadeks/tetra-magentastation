//! SQL rows for complete programming versions. Validation stays in the compiler.

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Error, Result, StationDocument, TargetProfile, invalid, model::*};

fn rows<T>(c: &Connection, sql: &str, id: &str, map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>> {
    Ok(c.prepare(sql)?.query_map([id], map)?.collect::<rusqlite::Result<_>>()?)
}

pub(crate) fn write(c: &Connection, id: &str, d: &StationDocument, target: &TargetProfile) -> Result<()> {
    let cp = &d.codeplug;
    let display = cp.features.home_display.as_ref();
    c.execute(
        "INSERT INTO codeplugs VALUES(?,?,?,?,?)",
        params![id, cp.id, cp.home_network, display.map(|h| h.enabled), display.map(|h| h.pid)],
    )?;
    let s = &d.subscriber;
    let r = &s.registration;
    c.execute(
        "INSERT INTO subscribers VALUES(?,?,?,?,?,?,?,?,?,?)",
        params![
            id,
            s.issi,
            s.subscriber_class,
            r.class_of_ms,
            r.initial_class_of_ms,
            r.initial_ssi,
            r.initial_mni,
            r.initial_groups,
            r.request_to_append_la,
            r.energy_saving_mode
        ],
    )?;
    let seeds = &d.legacy_seeds;
    let cell = &seeds.cell;
    c.execute(
        "INSERT INTO radio_seeds VALUES(?,?,?,?,?,?,?,?,?,?,?)",
        params![
            id,
            seeds.initial_downlink_hz,
            seeds.initial_uplink_hz,
            cell.main_carrier,
            cell.band,
            cell.offset_hz,
            cell.duplex_index,
            cell.custom_duplex_spacing,
            cell.reverse_operation,
            cell.location_area,
            cell.colour_code
        ],
    )?;
    c.execute(
        "INSERT INTO target_profiles VALUES(?,?,?,?,?,?)",
        params![
            id,
            target.target_id,
            target.max_scan_candidates as i64,
            target.max_initial_groups as i64,
            target.min_frequency_hz,
            target.max_frequency_hz
        ],
    )?;
    for (position, rate) in target.allowed_sample_rates.iter().enumerate() {
        c.execute("INSERT INTO target_sample_rates VALUES(?,?,?)", params![id, position as i64, rate])?;
    }
    for (name, (minimum, maximum)) in &target.gain_limits {
        c.execute(
            "INSERT INTO target_gain_limits VALUES(?,?,?,?)",
            params![id, name, minimum, maximum],
        )?;
    }
    for (position, n) in cp.networks.iter().enumerate() {
        c.execute(
            "INSERT INTO networks VALUES(?,?,?,?,?,?,?,?)",
            params![id, n.id, position as i64, n.name, n.order, n.mcc, n.mnc, n.priority_hint],
        )?;
        for (index, hz) in &n.duplex {
            c.execute("INSERT INTO network_duplex VALUES(?,?,?,?)", params![id, n.id, index, hz])?;
        }
    }
    for (position, f) in cp.folders.iter().enumerate() {
        c.execute(
            "INSERT INTO folders VALUES(?,?,?,?,?)",
            params![id, f.id, position as i64, f.name, f.order],
        )?;
    }
    for (position, g) in cp.talkgroups.iter().enumerate() {
        c.execute(
            "INSERT INTO talkgroups VALUES(?,?,?,?,?,?,?,?)",
            params![id, g.id, position as i64, g.name, g.order, g.gssi, g.folder, g.class_of_usage_hint],
        )?;
    }
    for (position, f) in cp.frequency_lists.iter().enumerate() {
        let kind = match f.source {
            FrequencySource::List { .. } => "list",
            FrequencySource::Range { .. } => "range",
        };
        c.execute(
            "INSERT INTO frequency_lists VALUES(?,?,?,?,?,?,?)",
            params![id, f.id, position as i64, f.name, f.order, f.dwell_ms_hint, kind],
        )?;
        match &f.source {
            FrequencySource::List { frequencies_hz } => {
                for (position, hz) in frequencies_hz.iter().enumerate() {
                    c.execute(
                        "INSERT INTO frequency_entries VALUES(?,?,?,?)",
                        params![id, f.id, position as i64, hz],
                    )?;
                }
            }
            FrequencySource::Range {
                band,
                start_carrier,
                stop_carrier,
                step,
                offsets_hz,
            } => {
                c.execute(
                    "INSERT INTO frequency_ranges VALUES(?,?,?,?,?,?)",
                    params![id, f.id, band, start_carrier, stop_carrier, step],
                )?;
                for (position, hz) in offsets_hz.iter().enumerate() {
                    c.execute(
                        "INSERT INTO frequency_offsets VALUES(?,?,?,?)",
                        params![id, f.id, position as i64, hz],
                    )?;
                }
            }
        }
    }
    for (position, list) in cp.acquisition.iter().enumerate() {
        c.execute("INSERT INTO acquisition VALUES(?,?,?)", params![id, position as i64, list])?;
    }
    for (position, s) in cp.scanlists.iter().enumerate() {
        c.execute(
            "INSERT INTO scanlists VALUES(?,?,?,?,?)",
            params![id, s.id, position as i64, s.name, s.order],
        )?;
        for (position, g) in s.talkgroups.iter().enumerate() {
            c.execute("INSERT INTO scan_members VALUES(?,?,?,?)", params![id, s.id, position as i64, g])?;
        }
    }
    let (mode, home) = match &cp.startup.choice {
        StartupChoice::Programmed { home } => ("programmed", home),
        StartupChoice::LastValid { fallback } => ("last_valid", fallback),
    };
    c.execute(
        "INSERT INTO startup VALUES(?,?,?,?,?)",
        params![id, mode, home.talkgroup, home.folder, home.scanlist],
    )?;
    for (position, g) in cp.startup.attach_talkgroups.iter().enumerate() {
        c.execute("INSERT INTO startup_groups VALUES(?,?,?)", params![id, position as i64, g])?;
    }
    for (position, g) in cp.startup.raw_attach_groups.iter().enumerate() {
        c.execute("INSERT INTO startup_raw VALUES(?,?,?)", params![id, position as i64, g])?;
    }
    for (position, s) in cp.startup.enabled_scanlists.iter().enumerate() {
        c.execute("INSERT INTO startup_scanlists VALUES(?,?,?)", params![id, position as i64, s])?;
    }
    for (position, g) in cp.gateways.iter().enumerate() {
        c.execute(
            "INSERT INTO gateways VALUES(?,?,?,?,?,?,?)",
            params![id, g.id, position as i64, g.name, g.order, g.gateway_issi, g.prefix],
        )?;
    }
    for (position, h) in cp.legacy.carrier_hints.iter().enumerate() {
        c.execute(
            "INSERT INTO carrier_hints VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                id,
                h.id,
                position as i64,
                h.name,
                h.order,
                h.band,
                h.carrier,
                h.offset_hz,
                h.colour_code,
                h.duplex_index,
                h.custom_duplex_spacing,
                h.rx_only_hint
            ],
        )?;
    }
    Ok(())
}

pub(crate) fn target(c: &Connection, id: &str) -> Result<TargetProfile> {
    let mut target = c
        .query_row(
            "SELECT target_id,max_scan_candidates,max_initial_groups,min_frequency_hz,max_frequency_hz
        FROM target_profiles WHERE revision_id=?",
            [id],
            |r| {
                Ok(TargetProfile {
                    target_id: r.get(0)?,
                    max_scan_candidates: usize::from(r.get::<_, u16>(1)?),
                    max_initial_groups: usize::from(r.get::<_, u8>(2)?),
                    min_frequency_hz: r.get(3)?,
                    max_frequency_hz: r.get(4)?,
                    allowed_sample_rates: Vec::new(),
                    gain_limits: Default::default(),
                })
            },
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    target.allowed_sample_rates = rows(
        c,
        "SELECT rate FROM target_sample_rates WHERE revision_id=? ORDER BY position",
        id,
        |r| r.get(0),
    )?;
    target.gain_limits = rows(
        c,
        "SELECT name,minimum,maximum FROM target_gain_limits WHERE revision_id=? ORDER BY name",
        id,
        |r| Ok((r.get::<_, String>(0)?, (r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))),
    )?
    .into_iter()
    .collect();
    Ok(target)
}

pub(crate) fn read(c: &Connection, id: &str) -> Result<StationDocument> {
    let (codeplug_id, home_network, enabled, pid): (String, String, Option<bool>, Option<u8>) = c
        .query_row(
            "SELECT id,home_network,home_display_enabled,home_display_pid FROM codeplugs WHERE revision_id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?
        .ok_or(Error::NotFound)?;
    let subscriber = c.query_row(
        "SELECT issi,subscriber_class,class_of_ms,initial_class_of_ms,initial_ssi,initial_mni,
        initial_groups,request_to_append_la,energy_saving_mode FROM subscribers WHERE revision_id=?",
        [id],
        |r| {
            Ok(Subscriber {
                issi: r.get(0)?,
                subscriber_class: r.get(1)?,
                registration: Registration {
                    class_of_ms: r.get(2)?,
                    initial_class_of_ms: r.get(3)?,
                    initial_ssi: r.get(4)?,
                    initial_mni: r.get(5)?,
                    initial_groups: r.get(6)?,
                    request_to_append_la: r.get(7)?,
                    energy_saving_mode: r.get(8)?,
                },
            })
        },
    )?;
    let legacy_seeds = c.query_row(
        "SELECT initial_downlink_hz,initial_uplink_hz,main_carrier,band,offset_hz,duplex_index,
        custom_duplex_spacing,reverse_operation,location_area,colour_code FROM radio_seeds WHERE revision_id=?",
        [id],
        |r| {
            Ok(LegacySeeds {
                initial_downlink_hz: r.get(0)?,
                initial_uplink_hz: r.get(1)?,
                cell: CellSeed {
                    main_carrier: r.get(2)?,
                    band: r.get(3)?,
                    offset_hz: r.get(4)?,
                    duplex_index: r.get(5)?,
                    custom_duplex_spacing: r.get(6)?,
                    reverse_operation: r.get(7)?,
                    location_area: r.get(8)?,
                    colour_code: r.get(9)?,
                },
            })
        },
    )?;
    let mut networks = rows(
        c,
        "SELECT id,name,display_order,mcc,mnc,priority_hint FROM networks WHERE revision_id=? ORDER BY position",
        id,
        |r| {
            Ok(Network {
                id: r.get(0)?,
                name: r.get(1)?,
                order: r.get(2)?,
                mcc: r.get(3)?,
                mnc: r.get(4)?,
                priority_hint: r.get(5)?,
                duplex: Default::default(),
            })
        },
    )?;
    for n in &mut networks {
        n.duplex = c
            .prepare("SELECT idx,hz FROM network_duplex WHERE revision_id=? AND network_id=? ORDER BY idx")?
            .query_map(params![id, n.id], |r| Ok((r.get::<_, u8>(0)?, r.get::<_, u32>(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
    }
    let mut frequency_lists = rows(
        c,
        "SELECT id,name,display_order,dwell_ms_hint,kind FROM frequency_lists WHERE revision_id=? ORDER BY position",
        id,
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, u32>(2)?,
                r.get::<_, u32>(3)?,
                r.get::<_, String>(4)?,
            ))
        },
    )?
    .into_iter()
    .map(|(list_id, name, order, dwell_ms_hint, kind)| {
        let source = match kind.as_str() {
            "list" => FrequencySource::List {
                frequencies_hz: c
                    .prepare("SELECT hz FROM frequency_entries WHERE revision_id=? AND list_id=? ORDER BY position")?
                    .query_map(params![id, list_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?,
            },
            "range" => {
                let (band, start_carrier, stop_carrier, step) = c.query_row(
                    "SELECT band,start_carrier,stop_carrier,step FROM frequency_ranges WHERE revision_id=? AND list_id=?",
                    params![id, list_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?;
                let offsets_hz = c
                    .prepare("SELECT hz FROM frequency_offsets WHERE revision_id=? AND list_id=? ORDER BY position")?
                    .query_map(params![id, list_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                FrequencySource::Range {
                    band,
                    start_carrier,
                    stop_carrier,
                    step,
                    offsets_hz,
                }
            }
            _ => return Err(invalid("invalid stored frequency-list kind")),
        };
        Ok(FrequencyList {
            id: list_id,
            name,
            order,
            dwell_ms_hint,
            source,
        })
    })
    .collect::<Result<Vec<_>>>()?;
    let mut scanlists = rows(
        c,
        "SELECT id,name,display_order FROM scanlists WHERE revision_id=? ORDER BY position",
        id,
        |r| {
            Ok(Scanlist {
                id: r.get(0)?,
                name: r.get(1)?,
                order: r.get(2)?,
                talkgroups: Vec::new(),
            })
        },
    )?;
    for s in &mut scanlists {
        s.talkgroups = c
            .prepare("SELECT talkgroup_id FROM scan_members WHERE revision_id=? AND scanlist_id=? ORDER BY position")?
            .query_map(params![id, s.id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    let (mode, talkgroup, folder, scanlist): (String, Option<String>, Option<String>, Option<String>) = c.query_row(
        "SELECT mode,talkgroup_id,folder_id,scanlist_id FROM startup WHERE revision_id=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let home = HomeSelection {
        talkgroup,
        folder,
        scanlist,
    };
    let choice = match mode.as_str() {
        "programmed" => StartupChoice::Programmed { home },
        "last_valid" => StartupChoice::LastValid { fallback: home },
        _ => return Err(invalid("invalid stored startup mode")),
    };
    Ok(StationDocument {
        schema_version: DOCUMENT_VERSION,
        subscriber,
        legacy_seeds,
        codeplug: Codeplug {
            id: codeplug_id,
            home_network,
            networks,
            folders: rows(
                c,
                "SELECT id,name,display_order FROM folders WHERE revision_id=? ORDER BY position",
                id,
                |r| {
                    Ok(Folder {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        order: r.get(2)?,
                    })
                },
            )?,
            talkgroups: rows(
                c,
                "SELECT id,name,display_order,gssi,folder_id,class_hint FROM talkgroups WHERE revision_id=? ORDER BY position",
                id,
                |r| {
                    Ok(Talkgroup {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        order: r.get(2)?,
                        gssi: r.get(3)?,
                        folder: r.get(4)?,
                        class_of_usage_hint: r.get(5)?,
                    })
                },
            )?,
            frequency_lists: std::mem::take(&mut frequency_lists),
            acquisition: rows(
                c,
                "SELECT list_id FROM acquisition WHERE revision_id=? ORDER BY position",
                id,
                |r| r.get(0),
            )?,
            scanlists,
            startup: Startup {
                choice,
                attach_talkgroups: rows(
                    c,
                    "SELECT talkgroup_id FROM startup_groups WHERE revision_id=? ORDER BY position",
                    id,
                    |r| r.get(0),
                )?,
                raw_attach_groups: rows(c, "SELECT gssi FROM startup_raw WHERE revision_id=? ORDER BY position", id, |r| {
                    r.get(0)
                })?,
                enabled_scanlists: rows(
                    c,
                    "SELECT scanlist_id FROM startup_scanlists WHERE revision_id=? ORDER BY position",
                    id,
                    |r| r.get(0),
                )?,
            },
            gateways: rows(
                c,
                "SELECT id,name,display_order,issi,prefix FROM gateways WHERE revision_id=? ORDER BY position",
                id,
                |r| {
                    Ok(Gateway {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        order: r.get(2)?,
                        gateway_issi: r.get(3)?,
                        prefix: r.get(4)?,
                    })
                },
            )?,
            features: Features {
                home_display: match (enabled, pid) {
                    (Some(enabled), Some(pid)) => Some(HomeDisplay { enabled, pid }),
                    (None, None) => None,
                    _ => return Err(invalid("incomplete stored home display")),
                },
            },
            legacy: LegacyHints {
                carrier_hints: rows(
                    c,
                    "SELECT id,name,display_order,band,carrier,offset_hz,colour_code,duplex_index,
            custom_duplex_spacing,rx_only_hint FROM carrier_hints WHERE revision_id=? ORDER BY position",
                    id,
                    |r| {
                        Ok(CarrierHint {
                            id: r.get(0)?,
                            name: r.get(1)?,
                            order: r.get(2)?,
                            band: r.get(3)?,
                            carrier: r.get(4)?,
                            offset_hz: r.get(5)?,
                            colour_code: r.get(6)?,
                            duplex_index: r.get(7)?,
                            custom_duplex_spacing: r.get(8)?,
                            rx_only_hint: r.get(9)?,
                        })
                    },
                )?,
            },
        },
    })
}
