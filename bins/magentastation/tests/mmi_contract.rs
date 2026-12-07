//! Development-only extraction of the Serde declarations used by the public MMI.
use quote::ToTokens;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
use syn::{
    Attribute, Fields, GenericArgument, Item, PathArguments, Type,
    visit::{self, Visit},
};

const SOURCES: &[(&str, &[&str])] = &[
    ("crates/tetra-saps/src/tncc/mod.rs", &[]),
    ("crates/tetra-saps/src/tnsds/mod.rs", &[]),
    ("crates/tetra-saps/src/control/enums/sds_user_data.rs", &[]),
    ("crates/tetra-entities/src/tnmm/mod.rs", &[]),
    ("crates/tetra-entities/src/net_control/commands.rs", &[]),
    ("crates/tetra-entities/src/net_telemetry/events.rs", &[]),
    ("crates/tetra-entities/src/management/mod.rs", &[]),
    (
        "crates/tetra-entities/src/ms_interface/mod.rs",
        &["ServerFrame", "CallSnapshot", "CallStateWire", "CallKindWire", "FloorWire"],
    ),
    ("crates/tetra-core/src/control.rs", &[]),
    ("crates/tetra-config/src/magentastation/state.rs", &[]),
    ("crates/tetra-config/src/magentastation/sec_ms.rs", &["CfgMmRegistration"]),
    ("crates/tetra-config/src/magentastation/sec_phy.rs", &["PhyBackend"]),
    ("crates/tetra-station/src/model.rs", &[]),
    ("crates/tetra-station/src/shared.rs", &[]),
    (
        "crates/tetra-station/src/address_book.rs",
        &["AddressBookScope", "ContactRecord", "AddressBookPage", "AddressBookDocument"],
    ),
    ("crates/tetra-station/src/store.rs", &["RevisionToken", "Heads"]),
    ("crates/tetra-station/src/radio_key.rs", &["Metadata", "Operation"]),
    ("crates/tetra-station/src/compiler.rs", &["TargetProfile"]),
    ("bins/magentastation/src/host/supervisor.rs", &["EngineState"]),
    ("bins/magentastation/src/host/server.rs", &["ClientFrame"]),
    ("bins/magentastation/src/host/service.rs", &["Role", "ApiError", "CommandArgs"]),
    ("bins/magentastation/src/host/api.rs", &[]),
];

#[derive(Default)]
struct SerdeAttrs {
    default: bool,
    default_function: Option<String>,
    deny: bool,
    skip: bool,
    skip_if: Option<String>,
    rename: Option<String>,
    rename_all: Option<String>,
    tag: Option<String>,
    with: Option<String>,
}

fn attrs(attributes: &[Attribute]) -> SerdeAttrs {
    let mut result = SerdeAttrs::default();
    for attribute in attributes.iter().filter(|a| a.path().is_ident("serde")) {
        attribute
            .parse_nested_meta(|meta| {
                let name = meta.path.to_token_stream().to_string();
                match name.as_str() {
                    "default" => {
                        result.default = true;
                        if meta.input.peek(syn::Token![=]) {
                            result.default_function = Some(meta.value()?.parse::<syn::LitStr>()?.value());
                        }
                    }
                    "deny_unknown_fields" => result.deny = true,
                    "skip" => result.skip = true,
                    "rename" => result.rename = Some(meta.value()?.parse::<syn::LitStr>()?.value()),
                    "rename_all" => result.rename_all = Some(meta.value()?.parse::<syn::LitStr>()?.value()),
                    "tag" => result.tag = Some(meta.value()?.parse::<syn::LitStr>()?.value()),
                    "with" => result.with = Some(meta.value()?.parse::<syn::LitStr>()?.value()),
                    "remote" => {
                        let _: syn::LitStr = meta.value()?.parse()?;
                    }
                    "skip_serializing_if" => result.skip_if = Some(meta.value()?.parse::<syn::LitStr>()?.value()),
                    _ => return Err(meta.error(format!("unhandled public Serde rule {name}; update the contract extractor"))),
                }
                Ok(())
            })
            .unwrap();
    }
    result
}

fn derives(attributes: &[Attribute]) -> bool {
    attributes.iter().filter(|a| a.path().is_ident("derive")).any(|a| {
        a.to_token_stream()
            .to_string()
            .split(|c: char| !c.is_alphanumeric())
            .any(|name| matches!(name, "Serialize" | "Deserialize"))
    })
}

fn name(value: &str, rule: Option<&str>) -> String {
    match rule {
        None | Some("PascalCase") => value.to_owned(),
        Some("snake_case") => {
            let mut result = String::new();
            for (index, c) in value.chars().enumerate() {
                if c.is_uppercase() && index > 0 {
                    result.push('_');
                }
                result.extend(c.to_lowercase());
            }
            result
        }
        Some(other) => panic!("unhandled rename rule {other}"),
    }
}

fn ty(ty: &Type) -> Value {
    match ty {
        Type::Path(path) => {
            let segment = path.path.segments.last().unwrap();
            let n = segment.ident.to_string();
            let types: Vec<_> = match &segment.arguments {
                PathArguments::AngleBracketed(arguments) => arguments
                    .args
                    .iter()
                    .filter_map(|arg| if let GenericArgument::Type(t) = arg { Some(t) } else { None })
                    .collect(),
                _ => Vec::new(),
            };
            match n.as_str() {
                "Box" | "Arc" => ty_ref(types[0]),
                "Option" => json!({"nullable":ty_ref(types[0])}),
                "Vec" | "HashSet" | "BTreeSet" | "VecDeque" => json!({"array":ty_ref(types[0])}),
                "BTreeMap" | "HashMap" => json!({"object_values":ty_ref(types[1]),"key":ty_ref(types[0])}),
                "String" | "PathBuf" => json!("string"),
                "bool" => json!("boolean"),
                "u8" | "u16" | "u32" | "u64" | "i16" | "i32" | "i64" | "usize" => json!(n),
                "f32" | "f64" => json!("number"),
                "Value" => json!("json"),
                "Registration" => json!({"ref":"CfgMmRegistration"}),
                _ => {
                    if types.is_empty() {
                        json!({"ref":n})
                    } else {
                        json!({"ref":n,"parameters":types.into_iter().map(ty_ref).collect::<Vec<_>>()})
                    }
                }
            }
        }
        Type::Tuple(tuple) => json!({"tuple":tuple.elems.iter().map(ty_ref).collect::<Vec<_>>()}),
        other => panic!("unhandled public type {}", other.to_token_stream()),
    }
}

fn ty_ref(t: &Type) -> Value {
    ty(t)
}

fn fields(fields: &Fields, container: &SerdeAttrs) -> Value {
    let mut output = Vec::new();
    for (index, field) in fields.iter().enumerate() {
        let a = attrs(&field.attrs);
        if a.skip {
            continue;
        }
        let shape = a.with.map_or_else(|| ty(&field.ty), |with| json!({"ref":with}));
        let optional = shape.get("nullable").is_some() || a.default || container.default;
        let default_value = a.default_function.as_deref().map(|function| {
            assert_eq!(function, "empty_args", "capture the actual custom default");
            json!({})
        });
        output.push(json!({
            "name":a.rename.unwrap_or_else(||field.ident.as_ref().map_or_else(||index.to_string(),ToString::to_string)),
            "type":shape,"request_omission":if optional {"allowed"} else {"required"},
            "default":a.default || container.default,
            "default_function":a.default_function,"default_value":default_value,
            "output_omission":a.skip_if,
        }));
    }
    json!(output)
}

#[derive(Default)]
struct Catalog {
    types: BTreeMap<String, Value>,
    source: String,
    select: Vec<String>,
    operation: Option<String>,
    operations: BTreeMap<String, Value>,
}

impl Catalog {
    fn keep(&self, n: &str, attributes: &[Attribute]) -> bool {
        derives(attributes) && (self.select.is_empty() || self.select.iter().any(|name| name == n))
    }

    fn key(&self, n: &str) -> String {
        if n == "Args" {
            format!("{}Args", self.operation.as_ref().expect("local request arguments need operation"))
        } else {
            n.to_owned()
        }
    }
}

impl<'ast> Visit<'ast> for Catalog {
    fn visit_item_mod(&mut self, _: &'ast syn::ItemMod) {}

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        let mut operations = Vec::new();
        fn names(pattern: &syn::Pat, result: &mut Vec<String>) {
            match pattern {
                syn::Pat::Lit(lit) => {
                    if let syn::Lit::Str(value) = &lit.lit {
                        result.push(value.value());
                    }
                }
                syn::Pat::Or(pattern) => {
                    for case in &pattern.cases {
                        names(case, result);
                    }
                }
                _ => {}
            }
        }
        names(&arm.pat, &mut operations);
        let previous = self.operation.clone();
        if operations.iter().any(|name| name.contains('.')) {
            self.operation = operations.first().cloned();
            for op in &operations {
                self.operations.entry(op.clone()).or_insert(json!({"source":self.source}));
            }
        }
        visit::visit_arm(self, arm);
        self.operation = previous;
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        let n = item.ident.to_string();
        if !self.keep(&n, &item.attrs) {
            return;
        }
        let a = attrs(&item.attrs);
        let key = self.key(&n);
        let kind = match item.fields {
            Fields::Named(_) => "object",
            Fields::Unnamed(ref f) if f.unnamed.len() == 1 => "newtype",
            Fields::Unnamed(_) => "tuple",
            Fields::Unit => "null",
        };
        let definition = json!({"kind":kind,"fields":fields(&item.fields,&a),"unknown_fields":if a.deny {"reject"}else{"ignore"},
            "source":self.source,"parameters":item.generics.type_params().map(|p|p.ident.to_string()).collect::<Vec<_>>()});
        assert!(self.types.insert(key.clone(), definition).is_none(), "duplicate type {key}");
        if n == "Args" {
            self.operations.get_mut(self.operation.as_ref().unwrap()).unwrap()["arguments"] = json!({"ref":key});
        }
    }

    fn visit_item_enum(&mut self, item: &'ast syn::ItemEnum) {
        let n = item.ident.to_string();
        if !self.keep(&n, &item.attrs) {
            return;
        }
        let a = attrs(&item.attrs);
        let variants = item
            .variants
            .iter()
            .map(|v| {
                let va = attrs(&v.attrs);
                let kind = match v.fields {
                    Fields::Unit => "unit",
                    Fields::Named(_) => "object",
                    Fields::Unnamed(ref f) if f.unnamed.len() == 1 => "newtype",
                    _ => "tuple",
                };
                json!({"name":va.rename.unwrap_or_else(||name(&v.ident.to_string(),a.rename_all.as_deref())),
                "kind":kind,"fields":fields(&v.fields,&a)})
            })
            .collect::<Vec<_>>();
        assert!(
            self.types
                .insert(
                    n.clone(),
                    json!({"kind":"enum","tag":a.tag,"variants":variants,
            "unknown_fields":if a.deny {"reject"}else{"ignore"},"source":self.source})
                )
                .is_none(),
            "duplicate {n}"
        );
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn artifact(path: &str, contents: &str) {
    let path = root().join(path);
    if std::env::var_os("UPDATE_MMI_CONTRACT").is_some() {
        fs::write(&path, contents).unwrap();
    }
    assert_eq!(
        fs::read_to_string(path).unwrap().replace("\r\n", "\n"),
        contents,
        "MMI contract drift: regenerate with UPDATE_MMI_CONTRACT=1 cargo test -p magentastation --test mmi_contract"
    );
}

fn describe(t: &Value) -> String {
    if let Some(s) = t.as_str() {
        return s.into();
    }
    if let Some(v) = t.get("nullable") {
        return format!("{} or null", describe(v));
    }
    if let Some(v) = t.get("array") {
        return format!("array<{}>", describe(v));
    }
    if let Some(v) = t.get("object_values") {
        return format!("object<string({}), {}>", describe(&t["key"]), describe(v));
    }
    if let Some(v) = t.get("tuple") {
        return format!("[{}]", v.as_array().unwrap().iter().map(describe).collect::<Vec<_>>().join(", "));
    }
    let mut n = t["ref"].as_str().unwrap().to_string();
    if let Some(p) = t.get("parameters") {
        n.push_str(&format!(
            "<{}>",
            p.as_array().unwrap().iter().map(describe).collect::<Vec<_>>().join(", ")
        ));
    }
    n
}

fn table(output: &mut String, fields: &Value) {
    output.push_str("\n| Field | JSON value | May omit in request | Output |\n| --- | --- | --- | --- |\n");
    for f in fields.as_array().unwrap() {
        let omitted = match f["output_omission"].as_str() {
            Some(s) => format!("omitted when `{s}`"),
            None => "present".into(),
        };
        output.push_str(&format!(
            "| `{}` | `{}` | {} | {} |\n",
            f["name"].as_str().unwrap(),
            describe(&f["type"]),
            if f["default_function"].as_str().is_some() {
                format!("yes; `{}`", f["default_value"])
            } else if f["request_omission"] == "allowed" {
                if f["default"] == true {
                    "yes; type default".into()
                } else {
                    "yes; null".into()
                }
            } else {
                "no".into()
            },
            omitted
        ));
    }
}

#[test]
fn serialized_type_catalog_matches_public_declarations() {
    let catalog = catalog();
    let result = json!({"format":"magentastation-serde-types","format_version":1,
        "host_protocol":"magentastation-host-v1","document_schema":2,"types":catalog.types,
        "operation_argument_types":catalog.operations});
    artifact(
        "docs/mmi-types.json",
        &format!("{}\n", serde_json::to_string_pretty(&result).unwrap()),
    );
    let mut markdown = String::from(
        "# MMI field reference\n\nGenerated from the actual Serde declarations. Do not edit by hand.\nRead [MMI_PROTOCOL.md](MMI_PROTOCOL.md) first for accepted operations and narrower runtime limits.\nThis defines JSON fields, not on-air TETRA bit layouts.\n\n`u8`=0..255; `u16`=0..65535; `u32`=0..4294967295; `u64`=0..18446744073709551615.\n`i16`, `i32`, `i64` are signed 16/32/64-bit integers. `usize` is a nonnegative host-sized integer;\nuse the smaller operation limits, not the host word size. `number` is finite JSON numeric data.\n`json` means a dynamic JSON value whose concrete operation shape is defined in the protocol guide.\nKeep 64-bit values exact (Kotlin Long where in range; arbitrary precision for full unsigned values).\nObject map keys are JSON strings, even for numeric indices. Arrays of u8 are numbers, not Base64.\n\nAn enum with no tag uses `\"UnitVariant\"`, `{\"Variant\":value}` for one unnamed field,\n`{\"Variant\":[...]}` for multiple unnamed fields, or `{\"Variant\":{...fields...}}` for named fields.\nAn enum with a tag puts the named variant in that field, next to its named fields.\nNull fields are normally emitted; the Output column identifies exceptions.\nType defaults are described in [MMI_MANAGEMENT.md](MMI_MANAGEMENT.md); don't substitute null for non-null defaults.\n\n",
    );
    for (n, d) in &catalog.types {
        markdown.push_str(&format!("## {n}\n\n"));
        if d["kind"] == "enum" {
            markdown.push_str(&format!(
                "Encoding: {}. Unknown object fields: {}.\n",
                d["tag"]
                    .as_str()
                    .map_or("external variant name".into(), |tag| format!("internal tag `{tag}`")),
                d["unknown_fields"].as_str().unwrap()
            ));
            for v in d["variants"].as_array().unwrap() {
                markdown.push_str(&format!(
                    "\n### {n}.{}\n\nShape: {}.\n",
                    v["name"].as_str().unwrap(),
                    v["kind"].as_str().unwrap()
                ));
                if !v["fields"].as_array().unwrap().is_empty() {
                    table(&mut markdown, &v["fields"]);
                }
            }
        } else {
            markdown.push_str(&format!(
                "Shape: {}. Unknown fields: {}.\n",
                d["kind"].as_str().unwrap(),
                d["unknown_fields"].as_str().unwrap()
            ));
            table(&mut markdown, &d["fields"]);
        }
        markdown.push('\n');
    }
    artifact("docs/MMI_FIELDS.md", &markdown);
}

fn catalog() -> Catalog {
    let mut catalog = Catalog::default();
    for (source, select) in SOURCES {
        catalog.source = source.to_string();
        catalog.select = select.iter().map(|s| s.to_string()).collect();
        let parsed = syn::parse_file(&fs::read_to_string(root().join(source)).unwrap()).unwrap();
        if source.ends_with("/server.rs") {
            let function = parsed
                .items
                .iter()
                .find_map(|item| {
                    if let Item::Fn(f) = item {
                        (f.sig.ident == "empty_args").then_some(f)
                    } else {
                        None
                    }
                })
                .unwrap();
            assert_eq!(
                function.block.to_token_stream().to_string().replace(' ', ""),
                "{json!({})}",
                "capture the actual args default if it changes"
            );
        }
        for item in &parsed.items {
            match item {
                Item::Struct(_) | Item::Enum(_) => catalog.visit_item(item),
                Item::Impl(_) if source.ends_with("/api.rs") || source.ends_with("/service.rs") => catalog.visit_item(item),
                _ => {}
            }
        }
    }
    fn references(value: &Value, known: &BTreeMap<String, Value>) {
        match value {
            Value::Object(object) => {
                if let Some(reference) = object.get("ref").and_then(Value::as_str) {
                    assert!(
                        known.contains_key(reference) || reference == "T",
                        "unresolved wire type {reference}"
                    );
                }
                for v in object.values() {
                    references(v, known);
                }
            }
            Value::Array(values) => {
                for v in values {
                    references(v, known);
                }
            }
            _ => {}
        }
    }
    for definition in catalog.types.values() {
        references(definition, &catalog.types);
    }
    for (operation, arguments) in [
        ("radio.key.import", "ImportRadioKeyArgs"),
        ("radio.key.generate", "GenerateRadioKeyArgs"),
        ("radio.key.set_enabled", "EnableRadioKeyArgs"),
        ("config.apply", "ApplyArgs"),
        ("config.select_startup", "RevisionArgs"),
        ("config.validate", "DocumentArgs"),
        ("store.initialize", "DocumentArgs"),
        ("store.resume_initialization", "DocumentArgs"),
        ("maintenance.retain", "RetentionPolicy"),
        ("radio.command", "CommandArgs"),
        ("store.adopt", "Empty"),
        ("store.resume_restore", "maintenance.restoreArgs"),
    ] {
        assert!(catalog.types.contains_key(arguments));
        catalog.operations.get_mut(operation).unwrap()["arguments"] = json!({"ref":arguments});
    }
    for definition in catalog.operations.values_mut() {
        if definition.get("arguments").is_none() {
            definition["arguments"] = json!({"ref":"Empty"});
        }
    }
    catalog
}

fn checked<T: Serialize + DeserializeOwned>(value: Value) -> Value {
    let typed: T = serde_json::from_value(value).unwrap();
    let serialized = serde_json::to_value(typed).unwrap();
    let _: T = serde_json::from_value(serialized.clone()).unwrap();
    serialized
}

fn shape_sample(shape: &Value, types: &BTreeMap<String, Value>) -> Value {
    if let Some(primitive) = shape.as_str() {
        return match primitive {
            "string" => json!("example"),
            "boolean" => json!(false),
            "json" => json!({}),
            _ => json!(0),
        };
    }
    if shape.get("nullable").is_some() {
        return Value::Null;
    }
    if shape.get("array").is_some() {
        return json!([]);
    }
    if shape.get("object_values").is_some() {
        return json!({});
    }
    if let Some(elements) = shape.get("tuple") {
        return Value::Array(elements.as_array().unwrap().iter().map(|t| shape_sample(t, types)).collect());
    }
    let definition = &types[shape["ref"].as_str().unwrap()];
    if definition["kind"] == "enum" {
        variant_sample(&definition["variants"][0], definition, types)
    } else {
        fields_sample(&definition["fields"], definition["kind"].as_str().unwrap(), types)
    }
}

fn fields_sample(fields: &Value, kind: &str, types: &BTreeMap<String, Value>) -> Value {
    let fields = fields.as_array().unwrap();
    match kind {
        "unit" | "null" => Value::Null,
        "newtype" => shape_sample(&fields[0]["type"], types),
        "tuple" => Value::Array(fields.iter().map(|f| shape_sample(&f["type"], types)).collect()),
        "object" => Value::Object(
            fields
                .iter()
                .map(|f| (f["name"].as_str().unwrap().into(), shape_sample(&f["type"], types)))
                .collect(),
        ),
        _ => panic!("unsupported field shape {kind}"),
    }
}

fn variant_sample(variant: &Value, definition: &Value, types: &BTreeMap<String, Value>) -> Value {
    let n = variant["name"].as_str().unwrap();
    let mut value = fields_sample(&variant["fields"], variant["kind"].as_str().unwrap(), types);
    if let Some(tag) = definition["tag"].as_str() {
        if value.is_null() {
            value = json!({});
        }
        value.as_object_mut().unwrap().insert(tag.into(), json!(n));
        value
    } else if variant["kind"] == "unit" {
        json!(n)
    } else {
        json!({n:value})
    }
}

fn variants<T: Serialize + DeserializeOwned>(types: &BTreeMap<String, Value>, root: &str) -> Vec<Value> {
    let definition = &types[root];
    definition["variants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| checked::<T>(variant_sample(v, definition, types)))
        .collect()
}

#[test]
fn golden_examples_match_actual_serde() {
    use tetra_entities::{ms_interface::ServerFrame, net_control::ControlCommand, net_telemetry::TelemetryEvent};
    use tetra_station::{StationDocument, shared::OperatorState};
    let state: StationDocument = serde_json::from_str(include_str!("../../../example_config/codeplug.json")).unwrap();
    let types = catalog().types;
    let call = checked::<tetra_entities::ms_interface::CallSnapshot>(json!({
        "call_identifier":7,"state":"CallActive","kind":"Group","basic_service":null,
        "called_party_ssi":101,"calling_party_ssi":1000002,"current_speaker_ssi":1000002,
        "floor":"GrantedOther","transmission_request_allowed":true,"pending_tx_request":false,
        "receive_active":true,"transmit_active":false,"duplex":false
    }));
    for (field, enumeration) in [("state", "CallStateWire"), ("kind", "CallKindWire"), ("floor", "FloorWire")] {
        for variant in types[enumeration]["variants"].as_array().unwrap() {
            let mut probe = call.clone();
            probe[field] = variant["name"].clone();
            assert_eq!(checked::<tetra_entities::ms_interface::CallSnapshot>(probe.clone()), probe);
        }
    }
    let examples = json!({
        "call_snapshot":call,
        "syntax_only_control_variants":variants::<ControlCommand>(&types,"ControlCommand"),
        "syntax_only_response_variants":variants::<tetra_entities::net_control::ControlResponse>(&types,"ControlResponse"),
        "syntax_only_telemetry_variants":variants::<TelemetryEvent>(&types,"TelemetryEvent"),
        "syntax_only_nested_radio_frames":variants::<ServerFrame>(&types,"ServerFrame"),
        "station_document":serde_json::to_value(state).unwrap(),
        "operator_defaults":serde_json::to_value(OperatorState::default()).unwrap(),
        "registration_defaults":serde_json::to_value(tetra_station::model::Registration::default()).unwrap(),
        "startup_defaults":serde_json::to_value(tetra_station::model::Startup::default()).unwrap(),
        "legacy_seed_defaults":serde_json::to_value(tetra_station::model::LegacySeeds::default()).unwrap(),
        "radio_get_state":checked::<ControlCommand>(json!({"Management":{"GetState":{"handle":0}}})),
        "release_call":checked::<ControlCommand>(json!({"TnccRelease":{"handle":0,"call_identifier":7,"request":{"disconnect_cause":"UserRequestedDisconnection","disconnect_type":"LeaveCallWithoutDisconnection"}}})),
        "unpacked_speech":checked::<ControlCommand>(json!({"MsUplinkSpeech":{"call_identifier":7,"frame_bits":274,"data":vec![0u8;274]}})),
        "nested_speech":checked::<ServerFrame>(json!({"type":"speech","session":"host","payload":{"MsSpeechFrame":{
            "call_identifier":7,"timeslot":1,"sequence":5,"transmitting_party_ssi":1000002,"frame_bits":274,"bad_frame":true,"data":vec![0u8;274]
        }}})),
        "registration_event":checked::<TelemetryEvent>(json!({"MsRegistration":{"issi":1000001}})),
        "unsigned_64bit_sds":checked::<tetra_saps::control::enums::sds_user_data::SdsUserData>(json!({"Type3":u64::MAX})),
        "contact":checked::<tetra_station::model::Contact>(json!({"id":"dispatch","name":"Dispatch","callsign":null,"target":{"kind":"issi","issi":1000002}})),
        "history_cursor":checked::<tetra_station::shared::ChangeCursor>(json!({"store_id":"station","recovery_epoch":"epoch","sequence":17}))
    });
    artifact(
        "docs/mmi-examples.json",
        &format!("{}\n", serde_json::to_string_pretty(&examples).unwrap()),
    );
}

#[test]
fn literal_radio_examples_deserialize_as_the_documented_types() {
    let text = fs::read_to_string(root().join("docs/MMI_RADIO.md")).unwrap().replace("\r\n", "\n");
    let mut count = 0;
    for block in text.split("<!-- serde:").skip(1) {
        let (kind, rest) = block.split_once(" -->").unwrap();
        let json = rest.trim_start().strip_prefix("```json\n").unwrap().split_once("\n```").unwrap().0;
        let value: Value = serde_json::from_str(json).unwrap();
        match kind {
            "ControlCommand" => {
                checked::<tetra_entities::net_control::ControlCommand>(value);
            }
            "ControlResponse" => {
                checked::<tetra_entities::net_control::ControlResponse>(value);
            }
            "TelemetryEvent" => {
                checked::<tetra_entities::net_telemetry::TelemetryEvent>(value);
            }
            "ServerFrame" => {
                checked::<tetra_entities::ms_interface::ServerFrame>(value);
            }
            _ => panic!("unknown documented Serde example {kind}"),
        }
        count += 1;
    }
    assert!(count >= 10, "keep checked practical radio examples in the handoff");
}

#[test]
fn every_host_operation_has_a_documented_contract() {
    let text = format!(
        "{}\n{}",
        fs::read_to_string(root().join("docs/MMI_PROTOCOL.md")).unwrap(),
        fs::read_to_string(root().join("docs/MMI_MANAGEMENT.md")).unwrap()
    );
    for operation in catalog().operations.keys() {
        assert!(text.contains(&format!("`{operation}`")), "missing public operation {operation}");
    }
}
