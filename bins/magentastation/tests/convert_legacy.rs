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
        for name in ["legacy.toml", "station.json", "hardware.toml", "contacts.json"] {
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
    let contacts = fixture.0.join("contacts.json");
    fs::write(&input, format!("{OFFLINE}\n[[contact]]\nname = \"Dispatch\"\nissi = 123\n")).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--convert-legacy")
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .arg("--contacts-output")
        .arg(&contacts)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let original = fs::read(&output).unwrap();
    let document: tetra_station::StationDocument = serde_json::from_slice(&original).unwrap();
    assert_eq!(document.subscriber.issi, 1_000_001);
    let book: tetra_station::address_book::AddressBookDocument = serde_json::from_slice(&fs::read(contacts).unwrap()).unwrap();
    assert_eq!(book.contacts[0].name, "Dispatch");
    let value: serde_json::Value = serde_json::from_slice(&original).unwrap();
    assert!(value["codeplug"].get("contacts").is_none());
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

#[test]
fn hardware_is_extracted_to_host_toml_not_codeplug_or_diagnostics() {
    let fixture = Fixture::new();
    let input = fixture.0.join("legacy.toml");
    let output = fixture.0.join("station.json");
    let hardware = fixture.0.join("hardware.toml");
    let mut source = OFFLINE.replace(
        "backend = \"None\"",
        "backend = \"SoapySdr\"\n[phy_io.soapysdr]\ndevice = \"driver=fixture,secret=private-hardware-value\"\nsample_rate = 600000\nppm_err = 1.5\n",
    );
    source.push_str("\n[[frequency_list]]\nname = \"fixture-rx\"\nmode = \"List\"\nfrequencies = [439825000]\n");
    fs::write(&input, &source).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .args(["--convert-legacy"])
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .arg("--hardware-output")
        .arg(&hardware)
        .output()
        .unwrap();
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let document: serde_json::Value = serde_json::from_slice(&fs::read(&output).unwrap()).unwrap();
    assert!(document.get("device").is_none());
    let configuration: toml::Value = toml::from_str(&fs::read_to_string(&hardware).unwrap()).unwrap();
    assert_eq!(configuration["device"]["backend"].as_str(), Some("SoapySdr"));
    assert_eq!(
        configuration["device"]["soapysdr"]["selector"].as_str(),
        Some("driver=fixture,secret=private-hardware-value")
    );
    assert_eq!(configuration["device"]["soapysdr"]["sample_rate"].as_float(), Some(600000.0));
    assert_eq!(fs::read_to_string(input).unwrap(), source);
    assert!(!fs::read_to_string(output).unwrap().contains("private-hardware-value"));
    assert!(!String::from_utf8_lossy(&result.stderr).contains("private-hardware-value"));
    assert!(result.stdout.is_empty());
}

#[test]
fn existing_hardware_export_is_never_replaced_or_followed_by_partial_codeplug_export() {
    let fixture = Fixture::new();
    let input = fixture.0.join("legacy.toml");
    let output = fixture.0.join("station.json");
    let hardware = fixture.0.join("hardware.toml");
    fs::write(&input, OFFLINE).unwrap();
    fs::write(&hardware, "existing host settings").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--convert-legacy")
        .arg(input)
        .arg("--output")
        .arg(&output)
        .arg("--hardware-output")
        .arg(&hardware)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read_to_string(hardware).unwrap(), "existing host settings");
    assert!(!output.exists());
}

#[test]
fn existing_address_book_is_not_overwritten_or_followed_by_other_exports() {
    let fixture = Fixture::new();
    let input = fixture.0.join("legacy.toml");
    let output = fixture.0.join("station.json");
    let hardware = fixture.0.join("hardware.toml");
    let contacts = fixture.0.join("contacts.json");
    fs::write(&input, OFFLINE).unwrap();
    fs::write(&contacts, "existing contacts").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_magentastation"))
        .arg("--convert-legacy")
        .arg(input)
        .arg("--output")
        .arg(&output)
        .arg("--hardware-output")
        .arg(&hardware)
        .arg("--contacts-output")
        .arg(&contacts)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert_eq!(fs::read_to_string(contacts).unwrap(), "existing contacts");
    assert!(!output.exists());
    assert!(!hardware.exists());
}
