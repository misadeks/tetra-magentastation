use std::{fs, path::PathBuf, process::Command};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("magentastation-convert-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for name in ["legacy.toml", "station.json"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

const OFFLINE: &str = r#"
config_version = "0.7"
stack_mode = "Ms"
[phy_io]
backend = "None"
[net_info]
mcc = 901
mnc = 9999
[ms]
issi = 1000001
subscriber_class = 1
attach_groups = []
"#;

#[test]
fn conversion_is_offline_utf8_and_never_overwrites_an_existing_export() {
    let fixture = Fixture::new();
    let input = fixture.0.join("legacy.toml");
    let output = fixture.0.join("station.json");
    fs::write(&input, format!("{OFFLINE}\n[[contact]]\nname = \"Dispatch\"\nissi = 123\n")).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--convert-legacy")
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let original = fs::read(&output).unwrap();
    let document: tetra_station::StationDocument = serde_json::from_slice(&original).unwrap();
    assert_eq!(document.subscriber.issi, 1_000_001);
    assert_eq!(document.codeplug.contacts[0].name, "Dispatch");
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--convert-legacy")
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read(output).unwrap(), original);
}

#[test]
fn rejected_legacy_input_is_redacted_and_does_not_create_output() {
    let fixture = Fixture::new();
    let input = fixture.0.join("legacy.toml");
    let output = fixture.0.join("station.json");
    fs::write(&input, "password = \"conversion-test-secret\n").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--convert-legacy")
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!output.exists());
    assert!(!String::from_utf8_lossy(&result.stderr).contains("conversion-test-secret"));
    assert!(result.stdout.is_empty());
}
