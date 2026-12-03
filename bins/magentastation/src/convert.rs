use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
};

/// Convert programming only. This never opens a station database or radio.
pub fn legacy(input: &Path, output: Option<&Path>) -> Result<(), String> {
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
    if let Some(output) = output {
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
        if let Err(error) = file.write_all(&encoded).and_then(|_| file.sync_all()) {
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
    } else {
        std::io::stdout()
            .lock()
            .write_all(&encoded)
            .map_err(|error| format!("cannot write converted programming: {:?}", error.kind()))?;
    }
    for warning in imported.warnings {
        eprintln!("Conversion warning: {warning}");
    }
    Ok(())
}
