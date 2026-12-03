use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

/// Convert programming only. This never opens a station database or radio.
pub fn legacy(input: &Path, output: Option<&Path>, hardware_output: Option<&Path>, contacts_output: Option<&Path>) -> Result<(), String> {
    let mut source = String::new();
    File::open(input)
        .and_then(|file| file.take((1 << 20) + 1).read_to_string(&mut source))
        .map_err(|error| format!("cannot read legacy programming: {:?}", error.kind()))?;
    if source.len() > 1 << 20 {
        return Err("legacy programming exceeds one MiB".into());
    }
    let imported = tetra_station::import_legacy(&source).map_err(|error| format!("legacy conversion rejected: {error}"))?;
    let mut encoded = serde_json::to_vec_pretty(&imported.document).map_err(|_| "cannot encode station programming")?;
    encoded.push(b'\n');
    let hardware = if hardware_output.is_some() {
        let device = imported
            .host_device
            .as_ref()
            .ok_or("legacy input has no host hardware configuration to extract")?;
        Some(tetra_station::host_device_toml(device).map_err(|_| "cannot encode host hardware configuration")?)
    } else {
        None
    };
    let contacts = if contacts_output.is_some() {
        let book = tetra_station::address_book::AddressBookDocument {
            schema_version: 1,
            contacts: imported.contacts.clone(),
        };
        let mut bytes = serde_json::to_vec_pretty(&book).map_err(|_| "cannot encode shared contacts")?;
        bytes.push(b'\n');
        Some(bytes)
    } else {
        None
    };
    for path in [output, hardware_output, contacts_output].into_iter().flatten() {
        if path
            .try_exists()
            .map_err(|error| format!("cannot inspect export destination: {:?}", error.kind()))?
        {
            return Err("cannot create output: existing files are never overwritten".into());
        }
    }
    if let (Some(path), Some(hardware)) = (hardware_output, hardware) {
        write_new(path, hardware.as_bytes())?;
    }
    if let (Some(path), Some(contacts)) = (contacts_output, contacts) {
        write_new(path, &contacts).map_err(|error| {
            if hardware_output.is_some() {
                format!("{error}; the hardware export was already created")
            } else {
                error
            }
        })?;
    }
    let result = if let Some(output) = output {
        write_new(output, &encoded)
    } else {
        std::io::stdout()
            .lock()
            .write_all(&encoded)
            .map_err(|error| format!("cannot write converted programming: {:?}", error.kind()))
    };
    result.map_err(|error| {
        if hardware_output.is_some() || contacts_output.is_some() {
            format!("{error}; the separate requested exports were already created")
        } else {
            error
        }
    })?;
    if hardware_output.is_none() && imported.host_device.is_some() {
        eprintln!(
            "Conversion warning: SDR hardware is not part of codeplug JSON; use --hardware-output to extract its host [device] TOML configuration"
        );
    }
    if contacts_output.is_none() && !imported.contacts.is_empty() {
        eprintln!(
            "Conversion warning: contacts are not part of codeplug JSON; use --contacts-output to export the address book separately"
        );
    }
    for warning in imported.warnings {
        eprintln!("Conversion warning: {warning}");
    }
    Ok(())
}

fn write_new(output: &Path, encoded: &[u8]) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(output)
        .map_err(|error| format!("cannot create output (existing files are never overwritten): {:?}", error.kind()))?;
    if let Err(error) = file.write_all(encoded).and_then(|_| file.sync_all()) {
        drop(file);
        if let Err(cleanup) = std::fs::remove_file(output) {
            return Err(format!(
                "output write failed ({:?}); incomplete output could not be removed ({:?})",
                error.kind(),
                cleanup.kind()
            ));
        }
        return Err(format!("output write failed: {:?}", error.kind()));
    }
    Ok(())
}
