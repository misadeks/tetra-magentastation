use super::{
    ipc,
    service::{ApiError, ApiRequest, ApiResult, Role, Service},
    supervisor::{Notice, Target},
};
use crossbeam_channel::Receiver;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tetra_station::{Error, RevisionToken, StationDocument, Store, TargetProfile, bootstrap::HostConfig, store::ApplySelection};

#[cfg(test)]
#[path = "api_tests.rs"]
mod tests;

struct Stage {
    session: String,
    base: RevisionToken,
    document: StationDocument,
    created: Instant,
}

pub struct Worker {
    config: HostConfig,
    store: Option<Store>,
    service: Service,
    stages: HashMap<String, Stage>,
    target: TargetProfile,
    history: super::history::History,
    current_intent: Option<tetra_station::shared::OperatorState>,
    initial_operator_pending: bool,
    minimum_engine_generation: u64,
    fallback_attempted: bool,
    recording_generation_ready: Option<u64>,
}

pub fn decode<T: DeserializeOwned>(value: Value) -> Result<T, ApiError> {
    serde_json::from_value(value).map_err(|_| ApiError::new("invalid_request", "arguments do not match the typed operation schema"))
}

pub fn storage_error(error: Error) -> ApiError {
    match error {
        Error::Conflict => ApiError::new("conflict", "saved revision or record version changed"),
        Error::Validation(message) => ApiError::new("validation_failed", message),
        Error::NotFound => ApiError::new("not_found", "record or revision not found"),
        Error::TooLate => ApiError::new("too_late", "submission is no longer in cancellable host custody"),
        Error::ResyncRequired => ApiError::new("resync_required", "history cursor expired; take a new snapshot"),
        Error::BindingMismatch => ApiError::new("resync_required", "store identity or recovery epoch changed; reload the station"),
        Error::Quota(message) => ApiError::new("quota_exceeded", message),
        other => ApiError::new("store_unavailable", other.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Empty {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DocumentArgs {
    document: StationDocument,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionArgs {
    revision: RevisionToken,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyArgs {
    revision: RevisionToken,
    #[serde(default)]
    allow_disruption: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RadioKeyScope {
    host_lifetime: String,
    generation: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportRadioKeyArgs {
    scope: RadioKeyScope,
    operation_id: String,
    key: String,
    #[serde(default)]
    acknowledge_replacement: bool,
    #[serde(default)]
    acknowledge_insecure_provisioning: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GenerateRadioKeyArgs {
    scope: RadioKeyScope,
    operation_id: String,
    #[serde(default)]
    acknowledge_replacement: bool,
    #[serde(default)]
    acknowledge_insecure_provisioning: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnableRadioKeyArgs {
    scope: RadioKeyScope,
    operation_id: String,
    enabled: bool,
    #[serde(default)]
    acknowledge_network_key: bool,
    #[serde(default)]
    acknowledge_insecure_provisioning: bool,
}

fn radio_key_error(error: tetra_station::radio_key::KeyError) -> ApiError {
    use tetra_station::radio_key::KeyError;
    let code = match error {
        KeyError::Conflict => "conflict",
        KeyError::Busy => "busy",
        KeyError::InvalidKey => "invalid_request",
        KeyError::CommitUncertain => "key_commit_unknown",
        KeyError::InvalidRecord => "key_store_invalid",
        KeyError::NotConfigured => "key_not_configured",
        KeyError::AlreadyExists => "conflict",
        KeyError::Io(_) => "key_store_unavailable",
        KeyError::PendingFile => "key_store_recovery_required",
    };
    ApiError::new(code, error.to_string())
}

impl Worker {
    fn key_configuration(&self) -> Result<&tetra_station::bootstrap::RadioAuthenticationConfig, ApiError> {
        self.config.radio_authentication.as_ref().ok_or_else(|| {
            ApiError::new(
                "key_storage_not_configured",
                "radio-key storage must be configured locally on the host",
            )
        })
    }

    fn secure_key_commissioning(&self) -> bool {
        self.config.management.tls.is_some() && self.config.management.token_file.is_some() && !self.config.management.allow_unauthenticated
    }

    fn radio_key_status(&self) -> ApiResult {
        let Some(authentication) = &self.config.radio_authentication else {
            return Ok(json!({"configured_on_host":false,"commissioning_allowed":false,
                "reason":"Radio-key storage must be configured locally on the host."}));
        };
        let metadata = tetra_station::radio_key::metadata(&authentication.key_file).map_err(radio_key_error)?;
        let secure = self.secure_key_commissioning();
        let allowed = secure || authentication.allow_insecure_provisioning;
        let engine = self.service.supervisor.snapshot();
        Ok(json!({
            "configured_on_host":true,
            "scope":{"host_lifetime":self.service.lifetime,"generation":metadata.generation},
            "identity":{"issi":authentication.issi,"mcc":authentication.mcc,"mnc":authentication.mnc},
            "record":metadata,"commissioning_allowed":allowed,"secure_commissioning":secure,
            "engine_stopped":engine.state == "stopped",
            "reason":if allowed { None } else { Some("Key provisioning requires authenticated HTTPS or an explicit trusted-private-link host option.") }
        }))
    }

    fn key_commissioning_guard(&self, scope: &RadioKeyScope, acknowledge_insecure: bool) -> Result<(), ApiError> {
        let authentication = self.key_configuration()?;
        if scope.host_lifetime != self.service.lifetime {
            return Err(ApiError::new("conflict", "host changed; reload radio-key status before writing"));
        }
        if !self.secure_key_commissioning() {
            if !authentication.allow_insecure_provisioning {
                return Err(ApiError::new(
                    "forbidden",
                    "key provisioning requires authenticated HTTPS or explicit trusted-private-link commissioning",
                ));
            }
            if !acknowledge_insecure {
                return Err(ApiError::new(
                    "confirmation_required",
                    "this connection can expose keys or permit unauthorized replacement; explicitly confirm the trusted private link",
                ));
            }
        }
        let engine = self.service.supervisor.snapshot();
        if engine.state != "stopped" {
            return Err(ApiError::new(
                "busy",
                "stop the radio engine safely before changing its authentication key",
            ));
        }
        let selected = self.store()?.heads().map_err(storage_error)?.boot_selected;
        let document = self.store()?.read_revision(&selected).map_err(storage_error)?;
        let home = document
            .codeplug
            .networks
            .iter()
            .find(|network| network.id == document.codeplug.home_network)
            .ok_or_else(|| ApiError::new("validation_failed", "authentication home network is missing"))?;
        if document.subscriber.issi != authentication.issi || home.mcc != authentication.mcc || home.mnc != authentication.mnc {
            return Err(ApiError::new(
                "validation_failed",
                "radio-key storage is bound to a different boot-selected ITSI",
            ));
        }
        Ok(())
    }

    fn key_operation_id(id: &str) -> Result<uuid::Uuid, ApiError> {
        let operation = uuid::Uuid::parse_str(id).map_err(|_| ApiError::new("invalid_request", "key operation ID must be a UUID"))?;
        if operation.is_nil() {
            return Err(ApiError::new("invalid_request", "key operation ID must not be nil"));
        }
        Ok(operation)
    }

    fn key_changed(&self, metadata: &tetra_station::radio_key::Metadata) {
        self.service.broadcast("radio.key.changed", json!({"metadata":metadata}));
    }
    pub fn spawn(
        config: HostConfig,
        service: Service,
        requests: Receiver<ApiRequest>,
        notices: Receiver<Notice>,
        running: Arc<AtomicBool>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let target = config.radio_limits.clone().unwrap_or_default();
            let mut worker = Self {
                config,
                store: None,
                service,
                stages: HashMap::new(),
                target,
                history: Default::default(),
                current_intent: None,
                initial_operator_pending: true,
                minimum_engine_generation: 0,
                fallback_attempted: false,
                recording_generation_ready: None,
            };

            match Store::open(&worker.config.storage.database, &worker.config.storage.binding) {
                Ok(store) => {
                    worker.store = Some(store);
                    if let Some(store) = &mut worker.store
                        && let Err(error) = worker.history.recover(store, &worker.service)
                    {
                        worker.unavailable(storage_error(error));
                        worker.store = None;
                    }
                    worker.refresh_storage();
                    if let Err(error) = worker.start_boot() {
                        worker.service.broadcast("engine", json!({"state":"fault","reason":error.message}));
                        let mut engine = worker.service.supervisor.state.lock().unwrap();
                        engine.state = "fault".into();
                        engine.reason = Some(error.message);
                    }
                }
                Err(error) => worker.unavailable(storage_error(error)),
            }
            while running.load(Ordering::Acquire) {
                for notice in notices.try_iter().take(4) {
                    worker.notice(notice);
                }
                if let Ok(request) = requests.recv_timeout(Duration::from_millis(5)) {
                    if !worker.service.authorized(&request.session, Role::Management) {
                        let _ = request
                            .response
                            .try_send(Err(ApiError::new("forbidden", "management session is no longer authorized")));
                        continue;
                    }
                    let mut result = worker.request(&request.session, &request.op, request.args);
                    if result.is_ok()
                        && matches!(
                            request.op.as_str(),
                            "store.initialize"
                                | "store.initialize_legacy"
                                | "store.finalize_initialization"
                                | "store.adopt"
                                | "store.resume_initialization"
                                | "store.resume_adoption"
                                | "maintenance.restore"
                                | "store.resume_restore"
                        )
                    {
                        let recover = !matches!(request.op.as_str(), "store.initialize" | "store.initialize_legacy");
                        if let Err(error) = worker.fence_recovered_store(recover) {
                            result = Err(error);
                        }
                    }
                    if let Err(error) = &result
                        && error.code == "store_unavailable"
                    {
                        worker.unavailable(error.clone());
                    }
                    let _ = request.response.try_send(result);
                }
                worker.stages.retain(|_, stage| stage.created.elapsed() < Duration::from_secs(300));
                if worker.recording_generation_ready == Some(worker.service.supervisor.snapshot().generation)
                    && let Some(store) = &mut worker.store
                    && let Err(error) = worker.history.dispatch(store, &worker.service)
                {
                    worker.recording_failure(error);
                }
            }
            // The supervisor is joined by the host before this worker exits.
            for notice in notices.try_iter() {
                worker.notice(notice);
            }
        })
    }

    fn store(&self) -> Result<&Store, ApiError> {
        self.store.as_ref().ok_or_else(|| Self::storage_unavailable_error(&self.service))
    }
    fn store_mut(&mut self) -> Result<&mut Store, ApiError> {
        self.store.as_mut().ok_or_else(|| Self::storage_unavailable_error(&self.service))
    }

    fn storage_unavailable_error(service: &Service) -> ApiError {
        let storage = service.storage.lock().unwrap();
        ApiError::new(
            "store_unavailable",
            storage["reason"]
                .as_str()
                .unwrap_or("station storage requires explicit initialization or recovery"),
        )
    }

    fn unavailable(&mut self, error: ApiError) {
        *self.service.storage.lock().unwrap() = json!({"state":"unavailable","reason":error.message,"heads":null});
        self.service.revoke("storage unavailable");
        let _ = self.service.supervisor.stop();
        self.service.broadcast("health", self.service.health());
    }

    fn refresh_storage(&self) {
        let result = self.store().and_then(|store| store.heads().map_err(storage_error));
        *self.service.storage.lock().unwrap() = match result {
            Ok(heads) => json!({"state":"ready","reason":null,"heads":heads}),
            Err(error) => json!({"state":"unavailable","reason":error.message,"heads":null}),
        };
    }

    fn fence_recovered_store(&mut self, recover: bool) -> Result<(), ApiError> {
        self.minimum_engine_generation = self
            .service
            .supervisor
            .snapshot()
            .generation
            .checked_add(1)
            .ok_or_else(|| ApiError::new("internal", "engine generation exhausted"))?;
        self.history = Default::default();
        self.recording_generation_ready = None;
        self.current_intent = None;
        self.initial_operator_pending = true;
        if recover {
            if let Some(store) = &mut self.store {
                self.history.recover(store, &self.service).map_err(storage_error)?;
            }
        } else {
            self.service.recording_unknown.store(false, Ordering::Release);
        }
        self.refresh_storage();
        Ok(())
    }

    fn try_last_good_fallback(&mut self) {
        let engine = self.service.supervisor.snapshot();
        if !self.config.recovery.allow_last_good_fallback || self.fallback_attempted || engine.state != "fault" || engine.applying.is_some()
        {
            return;
        }
        let result = (|| {
            let heads = self.store()?.heads().map_err(storage_error)?;
            let Some(revision) = heads.last_good.filter(|good| good != &heads.boot_selected) else {
                return Ok::<_, ApiError>(None);
            };
            self.fallback_attempted = true;
            if let Some(selection) = self.store()?.applying().map_err(storage_error)? {
                self.store_mut()?.fail_apply(&selection).map_err(storage_error)?;
            }
            self.apply(ApplyArgs {
                revision,
                allow_disruption: true,
            })
            .map(Some)
        })();
        match result {
            Ok(Some(activation)) => self.service.broadcast("engine.fallback", activation),
            Ok(None) => {}
            Err(error) => {
                self.service.supervisor.state.lock().unwrap().reason = Some(format!("last-good fallback failed: {}", error.message));
                self.service.broadcast("engine.fallback", json!({"error":error}));
            }
        }
    }

    fn target(&self, revision: &RevisionToken, operation_id: String) -> Result<(Target, tetra_station::shared::OperatorState), ApiError> {
        let document = self.store()?.read_revision(revision).map_err(storage_error)?;
        let device = self.config.device.as_ref().ok_or_else(|| {
            ApiError::new(
                "engine_unavailable",
                "host TOML has no device configuration; explicitly provision hardware before engine startup",
            )
        })?;
        self.require_radio_limits()?;
        let (startup, mut warnings) = if let Some(current) = &self.current_intent {
            self.store()?.validate_operator_state(current, &document).map_err(storage_error)?;
            (current.clone(), Vec::new())
        } else {
            let mut remembered = self.store()?.operator_state().map_err(storage_error)?.state;
            let mut warnings = Vec::new();
            if matches!(
                &document.codeplug.startup.choice,
                tetra_station::model::StartupChoice::LastValid { .. }
            ) && let Some(id) = &remembered.selected_contact
            {
                match self.store()?.contact(id) {
                    Ok(_) => {}
                    Err(Error::NotFound) => {
                        remembered.selected_contact = None;
                        warnings.push("saved contact is no longer available; contact selection cleared".into());
                    }
                    Err(error) => return Err(storage_error(error)),
                }
            }
            let (startup, startup_warnings) = tetra_station::resolve_startup(&document, Some(&remembered)).map_err(storage_error)?;
            self.store()?.validate_operator_state(&startup, &document).map_err(storage_error)?;
            warnings.extend(startup_warnings);
            (startup, warnings)
        };
        let mut effective = tetra_station::materialize_with_intent(&document, &self.target, device, &startup).map_err(storage_error)?;
        warnings.append(&mut effective.warnings);
        let intent = runtime_intent(&document, &effective.startup_operator, self.target.max_initial_groups)?;
        if let Some(authentication) = &self.config.radio_authentication {
            let home = document
                .codeplug
                .networks
                .iter()
                .find(|network| network.id == document.codeplug.home_network)
                .ok_or_else(|| ApiError::new("validation_failed", "authentication home network is missing"))?;
            if authentication.issi != document.subscriber.issi || authentication.mcc != home.mcc || authentication.mnc != home.mnc {
                return Err(ApiError::new(
                    "validation_failed",
                    "radio authentication key is bound to a different ITSI",
                ));
            }
        }
        Ok((
            Target {
                revision: serde_json::to_value(revision).map_err(|_| ApiError::new("internal", "cannot encode revision"))?,
                engine_toml: effective.engine_toml,
                settings: effective.engine_settings,
                network_duplex: effective.network_duplex,
                frequency_limits: (self.target.min_frequency_hz, self.target.max_frequency_hz),
                warnings,
                operation_id,
                intent: Some(intent),
                radio_authentication: self.config.radio_authentication.clone(),
            },
            effective.startup_operator,
        ))
    }

    fn start_boot(&mut self) -> ApiResult {
        let heads = self.store()?.heads().map_err(storage_error)?;
        let pending = self.store()?.applying().map_err(storage_error)?;
        let revision = pending
            .as_ref()
            .map_or_else(|| heads.boot_selected.clone(), |selection| selection.revision.clone());
        let operation_id = pending
            .as_ref()
            .map_or_else(|| uuid::Uuid::new_v4().to_string(), |selection| selection.operation_id.clone());
        let (target, intent) = self.target(&revision, operation_id.clone())?;
        let selection = match pending {
            Some(selection) => selection,
            None => self.store_mut()?.select_apply(&revision, &operation_id).map_err(storage_error)?,
        };
        if let Err(reason) = self.service.supervisor.start(target) {
            self.store_mut()?.fail_apply(&selection).map_err(storage_error)?;
            return Err(ApiError::new("engine_unavailable", reason));
        }
        self.current_intent = Some(intent);
        Ok(json!({"revision":selection.revision,"operation_id":selection.operation_id,"state":"applying"}))
    }

    fn notice(&mut self, notice: Notice) {
        let generation = match &notice {
            Notice::Ready { generation, .. } | Notice::Interrupted { generation, .. } | Notice::Event { generation, .. } => *generation,
        };
        if generation < self.minimum_engine_generation {
            return;
        }
        match notice {
            Notice::Ready { target, generation } => {
                let live = self.service.supervisor.snapshot();
                if live.generation != generation || live.state != "starting" {
                    return;
                }
                let result = (|| {
                    let revision: RevisionToken = decode(target.revision.clone())?;
                    if self.initial_operator_pending
                        && let Some(intent) = self.current_intent.clone()
                    {
                        let record = self.store()?.operator_state().map_err(storage_error)?;
                        if record.state != intent {
                            let document = self.store()?.read_revision(&revision).map_err(storage_error)?;
                            self.store_mut()?
                                .update_operator(record.version, &intent, &document)
                                .map_err(storage_error)?;
                        }
                    }
                    self.store_mut()?.pin_engine_revision(Some(&revision)).map_err(storage_error)?;
                    let selection = ApplySelection {
                        operation_id: target.operation_id.clone(),
                        revision,
                    };
                    self.store_mut()?.record_initialized(&selection).map_err(storage_error)?;
                    Ok::<_, ApiError>(())
                })();
                if let Err(error) = result {
                    self.unavailable(error);
                } else {
                    self.refresh_storage();
                    let Some(active) = self.service.supervisor.publish_ready(&target, generation) else {
                        return;
                    };
                    self.initial_operator_pending = false;
                    self.recording_generation_ready = Some(generation);
                    self.service
                        .broadcast("engine", json!({"state":"ready","engine_generation":generation,"active":active}));
                    self.service.broadcast("configuration", self.service.status());
                }
            }
            Notice::Interrupted {
                generation,
                reason,
                terminal,
                activation,
            } => {
                self.service.revoke_generation(generation, &reason);
                if self.recording_generation_ready == Some(generation) {
                    self.recording_generation_ready = None;
                }
                self.service.recording_unknown.store(true, Ordering::Release);
                if let Some(store) = &mut self.store
                    && let Err(error) = store.pin_engine_revision(None)
                {
                    self.recording_failure(error);
                }
                if let Some(store) = &mut self.store
                    && let Err(error) = self.history.interrupted(store, &self.service, generation, &reason)
                {
                    self.recording_failure(error);
                }
                self.service.broadcast(
                    "engine",
                    json!({"state":"interrupted","engine_generation":generation,"reason":reason}),
                );
                if terminal && let Some(activation) = activation {
                    let settled = (|| {
                        if let Some(selection) = self.store()?.applying().map_err(storage_error)?
                            && selection.operation_id == activation.operation_id
                            && serde_json::to_value(&selection.revision)
                                .map_err(|_| ApiError::new("internal", "cannot encode activation"))?
                                == activation.identity.revision
                        {
                            self.store_mut()?.fail_apply(&selection).map_err(storage_error)?;
                        }
                        Ok::<_, ApiError>(())
                    })();
                    if let Err(error) = settled {
                        self.unavailable(error);
                    }
                    self.refresh_storage();
                }
                self.try_last_good_fallback();
            }
            Notice::Event { generation, event } => match event {
                ipc::FromEngine::Frame { payload } if !matches!(payload, tetra_entities::ms_interface::ServerFrame::Snapshot { .. }) => {
                    self.service
                        .broadcast("radio.event", json!({"engine_generation":generation,"payload":payload}));
                }
                ipc::FromEngine::Response { id, lease, payload } => {
                    if self.store.is_some() && !id.contains(':') {
                        let result = self.history.response(self.store.as_mut().unwrap(), &self.service, &id, payload);
                        if let Err(error) = result {
                            self.recording_failure(error);
                        }
                        self.history_changed();
                    } else if let Some((session, command_id)) = id.split_once(':') {
                        self.service.direct(
                            session,
                            "radio.response",
                            json!({"command_id":command_id,"engine_generation":generation,"lease":lease,"payload":payload}),
                        );
                    }
                }
                ipc::FromEngine::Rejected { id, code } => {
                    if self.store.is_some() && !id.contains(':') {
                        let result = self.history.rejected(self.store.as_mut().unwrap(), &self.service, &id, &code);
                        if let Err(error) = result {
                            self.recording_failure(error);
                        }
                        self.history_changed();
                    } else if let Some((session, command_id)) = id.split_once(':') {
                        self.service.direct(
                            session,
                            "radio.response",
                            json!({"command_id":command_id,"engine_generation":generation,"error":{"code":code,"message":"engine rejected command or outcome is unknown"}}),
                        );
                    }
                }
                ipc::FromEngine::Gap { count } => {
                    self.service.recording_dropped.fetch_add(count, Ordering::AcqRel);
                    self.service.broadcast("history", json!({"gap":true,"known_dropped":count}));
                    if let Some(store) = &mut self.store
                        && let Err(error) = self
                            .history
                            .gap(store, &self.service, Some(count), "bounded engine recording queue overflow")
                    {
                        self.recording_failure(error);
                    }
                }
                ipc::FromEngine::Record { payload, observed_ms } => {
                    if let Some(store) = &mut self.store {
                        let queue_age = ipc::monotonic_ms().saturating_sub(observed_ms);
                        let started = Instant::now();
                        let result = self.history.record(store, &self.service, generation, payload, observed_ms);
                        let commit_ms = started.elapsed().as_millis() as u64;
                        let delay = queue_age.saturating_add(commit_ms);
                        self.service.recording_commit_ms.fetch_max(commit_ms, Ordering::AcqRel);
                        self.service.recording_max_delay_ms.fetch_max(delay, Ordering::AcqRel);
                        if delay > 250 {
                            self.service.recording_deadline_overruns.fetch_add(1, Ordering::AcqRel);
                        }
                        if let Err(error) = result {
                            self.recording_failure(error);
                        } else {
                            self.history_changed();
                        }
                    }
                }
                ipc::FromEngine::Operation { payload, operation_id } => {
                    self.service.broadcast("radio.operation",json!({
                        "engine_generation":generation,"operation_id":operation_id.as_deref().map(|id|id.split_once(':').map_or(id,|(_,id)|id)),
                        "outcome":payload
                    }));
                }

                _ => {}
            },
        }
    }

    fn history_changed(&self) {
        if let Some(store) = &self.store
            && let Ok(sync) = store.sync_status()
        {
            self.service.broadcast("history", json!({"head":sync.head}));
        }
    }

    fn recording_failure(&mut self, error: Error) {
        let error = storage_error(error);
        self.service.recording_unknown.store(true, Ordering::Release);
        self.service.recording_dropped.fetch_add(1, Ordering::AcqRel);
        self.service.broadcast("history", json!({"gap":true,"reason":error.message}));
        if error.code == "store_unavailable" {
            self.unavailable(error);
        }
    }

    fn validation(&self, document: &StationDocument) -> Value {
        let Some(device) = &self.config.device else {
            return json!({"valid":false,"errors":[{"path":"$host.device",
                "message":"host hardware settings are missing; configure a device or choose backend None before saving"}],
                "warnings":[],"restart_required":null});
        };
        if let Err(error) = self.require_radio_limits() {
            return json!({"valid":false,"errors":[{"path":"$host.radio_limits","message":error.message}],
                "warnings":[],"restart_required":null});
        }
        let compiled = tetra_station::materialize_engine(document, &self.target, device, self.current_intent.as_ref());
        match compiled {
            Ok(effective) => {
                let state = self.service.supervisor.snapshot();
                json!({"valid":true,"errors":[],"warnings":effective.warnings,
                    "restart_required":!state.matches_settings(&effective.engine_settings)})
            }
            Err(error) => json!({"valid":false,"errors":[{"path":"$","message":storage_error(error).message}],
                "warnings":[],"restart_required":null}),
        }
    }

    fn require_radio_limits(&self) -> Result<(), ApiError> {
        let Some(device) = &self.config.device else {
            return Err(ApiError::new("hardware_profile_unavailable", "host device settings are missing"));
        };
        if device.backend != tetra_config::magentastation::PhyBackend::SoapySdr {
            return Ok(());
        }
        let limits = self.config.radio_limits.as_ref().ok_or_else(|| {
            ApiError::new(
                "hardware_profile_unavailable",
                "real SDR use requires explicit host radio_limits; backend None is the offline choice",
            )
        })?;
        if limits.allowed_sample_rates.is_empty() {
            return Err(ApiError::new(
                "hardware_profile_unavailable",
                "radio_limits.allowed_sample_rates must explicitly list the permitted rates",
            ));
        }
        if let Some(soapy) = &device.soapysdr {
            for (direction, gains) in [("rx", &soapy.rx_gains), ("tx", &soapy.tx_gains)] {
                for name in gains.keys() {
                    if !limits.gain_limits.contains_key(&format!("{direction}:{name}")) {
                        return Err(ApiError::new(
                            "hardware_profile_unavailable",
                            format!("radio_limits.gain_limits needs an explicit range for {direction}:{name}"),
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_for_write(&self, document: &StationDocument) -> ApiResult {
        let validation = self.validation(document);
        if validation["valid"] != true {
            let mut error = ApiError::new("validation_failed", "candidate could not be compiled");
            error.details = Some(json!({"validation":validation}));
            return Err(error);
        }
        Ok(validation)
    }

    fn stage(&mut self, session: &str, document: StationDocument, base: RevisionToken) -> ApiResult {
        let current = self.store()?.heads().map_err(storage_error)?.saved;
        if current != base {
            return Err(ApiError::new("conflict", "stage base is not the current saved revision"));
        }
        let validation = self.validate_for_write(&document)?;
        self.stages.retain(|_, stage| stage.session != session);
        if self.stages.len() >= 16 {
            return Err(ApiError::new("busy", "stage capacity reached"));
        }
        let before = self.store()?.read_revision(&base).map_err(storage_error)?;
        let diff = changed_paths(
            &serde_json::to_value(before).map_err(|_| ApiError::new("internal", "cannot encode diff"))?,
            &serde_json::to_value(&document).map_err(|_| ApiError::new("internal", "cannot encode diff"))?,
        );
        let id = uuid::Uuid::new_v4().to_string();
        self.stages.insert(
            id.clone(),
            Stage {
                session: session.into(),
                base: base.clone(),
                document: document.clone(),
                created: Instant::now(),
            },
        );
        Ok(
            json!({"stage_id":id,"base_revision":base,"restart_required":validation["restart_required"],
            "validation":validation,"diff":{"changed_paths":diff},"document":document}),
        )
    }

    fn config_read(&self, revision: Option<RevisionToken>) -> ApiResult {
        let heads = self.store()?.heads().map_err(storage_error)?;
        let revision = revision.unwrap_or(heads.saved);
        let document = self.store()?.read_revision(&revision).map_err(storage_error)?;
        let engine = self.service.supervisor.snapshot();
        Ok(json!({"revision":revision,"document":document,"boot_selected":heads.boot_selected,
            "active":engine.active,"applying":engine.applying,"last_good":heads.last_good}))
    }

    fn apply(&mut self, args: ApplyArgs) -> ApiResult {
        let engine = self.service.supervisor.snapshot();
        if matches!(engine.state.as_str(), "starting" | "stopping") || engine.applying.is_some() {
            return Err(ApiError::new("busy", "an engine lifecycle operation is already in progress"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (target, intent) = self.target(&args.revision, id.clone())?;
        let same = engine.matches_settings(&target.settings);
        if !same && engine.state == "ready" {
            self.service
                .supervisor
                .quiesce(args.allow_disruption)
                .map_err(|e| ApiError::new("busy", e))?;
        }
        let selection = self.store_mut()?.select_apply(&args.revision, &id).map_err(storage_error)?;
        if same {
            if let Err(reason) = self.service.supervisor.publish_metadata(target) {
                let _ = self.store_mut()?.fail_apply(&selection);
                return Err(ApiError::new("engine_unavailable", reason));
            }
            self.store_mut()?.record_initialized(&selection).map_err(storage_error)?;
        } else {
            self.service.revoke("configuration activation");
            if let Err(reason) = self.service.supervisor.start(target) {
                let _ = self.store_mut()?.fail_apply(&selection);
                return Err(ApiError::new("engine_unavailable", reason));
            }
        }
        self.current_intent = Some(intent);
        self.refresh_storage();
        self.service.broadcast("configuration", self.service.status());
        Ok(json!({"revision":args.revision,"operation_id":id,"state":if same{"active"}else{"applying"}}))
    }

    fn backup_path(&self, id: &str) -> Result<PathBuf, ApiError> {
        let uuid = uuid::Uuid::parse_str(id).map_err(|_| ApiError::new("invalid_request", "backup ID must be server-generated UUID"))?;
        let directory = self
            .config
            .recovery
            .backup_directory
            .as_ref()
            .ok_or_else(|| ApiError::new("unsupported", "backup directory is not configured"))?;
        Ok(directory.join(format!("{uuid}.sqlite")))
    }

    fn request(&mut self, session: &str, op: &str, args: Value) -> ApiResult {
        if matches!(
            op,
            "config.commit" | "messages.submit" | "maintenance.import" | "store.initialize" | "contacts.save"
        ) {
            self.require_headroom(4 * 1024 * 1024)?;
        }
        match op {
            "radio.key.status" => {
                let _: Empty = decode(args)?;
                self.radio_key_status()
            }
            "radio.key.import" => {
                let args: ImportRadioKeyArgs = decode(args)?;
                let key = tetra_station::radio_key::KeyInput::from_hex(args.key).map_err(radio_key_error)?;
                self.key_commissioning_guard(&args.scope, args.acknowledge_insecure_provisioning)?;
                let operation = Self::key_operation_id(&args.operation_id)?;
                let path = &self.key_configuration()?.key_file;
                let current = tetra_station::radio_key::metadata(path).map_err(radio_key_error)?;
                if current.configured
                    && !args.acknowledge_replacement
                    && current.last_operation.as_deref() != Some(operation.to_string().as_str())
                {
                    return Err(ApiError::new(
                        "confirmation_required",
                        "replacing a radio key requires explicit acknowledgement and coordination with the network",
                    ));
                }
                let result = tetra_station::radio_key::provision(
                    path,
                    args.scope.generation,
                    operation,
                    tetra_station::radio_key::Operation::Import,
                    &key,
                )
                .map_err(radio_key_error)?;
                self.key_changed(&result.metadata);
                Ok(json!({"saved":true,"metadata":result.metadata,"replayed":result.replayed,"requires_engine_start":true}))
            }
            "radio.key.generate" => {
                let args: GenerateRadioKeyArgs = decode(args)?;
                self.key_commissioning_guard(&args.scope, args.acknowledge_insecure_provisioning)?;
                let operation = Self::key_operation_id(&args.operation_id)?;
                let path = &self.key_configuration()?.key_file;
                let current = tetra_station::radio_key::metadata(path).map_err(radio_key_error)?;
                if current.last_operation.as_deref() == Some(operation.to_string().as_str())
                    && current.last_operation_kind == Some(tetra_station::radio_key::Operation::Generate)
                {
                    let metadata = tetra_station::radio_key::confirm_generation_replay(path, operation).map_err(radio_key_error)?;
                    return Ok(json!({"saved":true,"metadata":metadata,"replayed":true,"generated_key":null,
                        "key_can_be_read_back":false,"requires_engine_start":true}));
                }
                if current.configured
                    && !args.acknowledge_replacement
                    && current.last_operation.as_deref() != Some(operation.to_string().as_str())
                {
                    return Err(ApiError::new(
                        "confirmation_required",
                        "generation replaces the current key; coordinate the replacement with the network",
                    ));
                }
                use rand::TryRngCore;
                let mut bytes = [0u8; 16];
                let generated = rand::rngs::OsRng.try_fill_bytes(&mut bytes);
                let key = tetra_station::radio_key::KeyInput::from_bytes(&mut bytes);
                generated.map_err(|_| ApiError::new("entropy_unavailable", "secure radio-key generation is unavailable"))?;
                let result = tetra_station::radio_key::provision(
                    path,
                    args.scope.generation,
                    operation,
                    tetra_station::radio_key::Operation::Generate,
                    &key,
                )
                .map_err(radio_key_error)?;
                self.key_changed(&result.metadata);
                let shown = if result.replayed { None } else { Some(key.display_once()) };
                Ok(
                    json!({"saved":true,"metadata":result.metadata,"replayed":result.replayed,"generated_key":shown,
                    "key_can_be_read_back":false,"requires_engine_start":true}),
                )
            }
            "radio.key.set_enabled" => {
                let args: EnableRadioKeyArgs = decode(args)?;
                self.key_commissioning_guard(&args.scope, args.acknowledge_insecure_provisioning)?;
                if args.enabled && !args.acknowledge_network_key {
                    return Err(ApiError::new(
                        "confirmation_required",
                        "confirm that the matching key is provisioned in the SwMI before enabling authentication",
                    ));
                }
                let operation = Self::key_operation_id(&args.operation_id)?;
                let metadata = tetra_station::radio_key::set_enabled(
                    &self.key_configuration()?.key_file,
                    args.scope.generation,
                    operation,
                    args.enabled,
                )
                .map_err(radio_key_error)?;
                self.key_changed(&metadata);
                Ok(json!({"saved":true,"metadata":metadata,"requires_engine_start":true}))
            }
            "config.read" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    revision: Option<RevisionToken>,
                }
                self.config_read(decode::<Args>(args)?.revision)
            }
            "config.validate" => Ok(self.validation(&decode::<DocumentArgs>(args)?.document)),
            "config.stage" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    document: StationDocument,
                    base_revision: RevisionToken,
                }
                let args: Args = decode(args)?;
                self.stage(session, args.document, args.base_revision)
            }
            "config.commit" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    stage_id: String,
                    expected_revision: RevisionToken,
                }
                let args: Args = decode(args)?;
                let stage = self
                    .stages
                    .get(&args.stage_id)
                    .ok_or_else(|| ApiError::new("not_found", "stage expired or not found"))?;
                if stage.session != session {
                    return Err(ApiError::new("forbidden", "stage belongs to another session"));
                }
                if stage.base != args.expected_revision {
                    return Err(ApiError::new("conflict", "commit revision differs from stage base"));
                }
                let document = stage.document.clone();
                self.validate_for_write(&document)?;
                let target = self.target.clone();
                let revision = self
                    .store_mut()?
                    .commit(&args.expected_revision, &document, &target, &args.stage_id)
                    .map_err(storage_error)?;
                self.refresh_storage();
                self.service.broadcast("configuration", json!({"saved":revision}));
                Ok(json!({"revision":revision,"document":document}))
            }
            "config.apply" => {
                self.fallback_attempted = false;
                self.apply(decode(args)?)
            }
            "config.select_startup" => {
                let revision = decode::<RevisionArgs>(args)?.revision;
                self.store_mut()?.select_startup(&revision).map_err(storage_error)?;
                self.refresh_storage();
                self.service.broadcast("configuration", self.service.status());
                Ok(json!({"boot_selected":revision}))
            }
            "engine.start" => {
                let _: Empty = decode(args)?;
                let engine = self.service.supervisor.snapshot();
                if matches!(engine.state.as_str(), "ready" | "starting" | "stopping") || engine.applying.is_some() {
                    return Err(ApiError::new("busy", "engine is already running or changing state"));
                }
                self.start_boot()
            }
            "engine.stop" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    #[serde(default)]
                    allow_disruption: bool,
                }
                let args: Args = decode(args)?;
                let engine = self.service.supervisor.snapshot();
                if engine.state == "ready" {
                    self.service
                        .supervisor
                        .quiesce(args.allow_disruption)
                        .map_err(|e| ApiError::new("busy", e))?;
                }
                self.service.revoke("engine stop requested");
                self.service.supervisor.stop().map_err(|e| ApiError::new("engine_unavailable", e))?;
                if let Some(selection) = self.store()?.applying().map_err(storage_error)? {
                    self.store_mut()?.fail_apply(&selection).map_err(storage_error)?;
                }
                Ok(json!({"state":"stopping"}))
            }
            "store.initialize" => {
                let document = decode::<DocumentArgs>(args)?.document;
                self.validate_for_write(&document)?;
                if self.store.is_some() {
                    return Err(ApiError::new("conflict", "station is already initialized"));
                }
                self.create_storage_directories()?;
                let store = Store::initialize(&self.config.storage.database, &self.config.storage.binding, &document, &self.target)
                    .map_err(storage_error)?;
                self.store = Some(store);
                self.refresh_storage();
                Ok(json!({"heads":self.store()?.heads().map_err(storage_error)?,"requires_engine_start":true}))
            }
            "store.finalize_initialization" | "store.adopt" => {
                let _: Empty = decode(args)?;
                if self.store.is_some() {
                    return Err(ApiError::new("conflict", "station is already open"));
                }
                let open = if op == "store.adopt" {
                    Store::adopt
                } else {
                    Store::finalize_initialization
                };
                self.store = Some(open(&self.config.storage.database, &self.config.storage.binding).map_err(storage_error)?);
                self.refresh_storage();
                Ok(json!({"heads":self.store()?.heads().map_err(storage_error)?,"requires_engine_start":true}))
            }
            "store.resume_initialization" => {
                let document = decode::<DocumentArgs>(args)?.document;
                self.validate_for_write(&document)?;
                if self.store.is_some() {
                    return Err(ApiError::new("conflict", "station is already open"));
                }
                self.create_storage_directories()?;
                self.store = Some(
                    Store::resume_initialization(&self.config.storage.database, &self.config.storage.binding, &document, &self.target)
                        .map_err(storage_error)?,
                );
                self.refresh_storage();
                Ok(json!({"heads":self.store()?.heads().map_err(storage_error)?,"requires_engine_start":true}))
            }
            "store.resume_adoption" => {
                let _: Empty = decode(args)?;
                if self.store.is_some() {
                    return Err(ApiError::new("conflict", "station is already open"));
                }
                self.store =
                    Some(Store::resume_adoption(&self.config.storage.database, &self.config.storage.binding).map_err(storage_error)?);
                self.refresh_storage();
                Ok(json!({"heads":self.store()?.heads().map_err(storage_error)?,"requires_engine_start":true}))
            }
            "store.initialize_legacy" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    document: String,
                }
                let imported = tetra_station::import_legacy(&decode::<Args>(args)?.document).map_err(storage_error)?;
                self.validate_for_write(&imported.document)?;
                if self.store.is_some() {
                    return Err(ApiError::new("conflict", "station is already initialized"));
                }
                self.create_storage_directories()?;
                self.store = Some(
                    Store::initialize(
                        &self.config.storage.database,
                        &self.config.storage.binding,
                        &imported.document,
                        &self.target,
                    )
                    .map_err(storage_error)?,
                );
                self.refresh_storage();
                Ok(
                    json!({"heads":self.store()?.heads().map_err(storage_error)?,"document":imported.document,"contacts":imported.contacts,"warnings":imported.warnings,"host_device":imported.host_device,"requires_engine_start":true}),
                )
            }
            "maintenance.export" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    format: String,
                    revision: Option<RevisionToken>,
                }
                let args: Args = decode(args)?;
                let revision = args.revision.unwrap_or(self.store()?.heads().map_err(storage_error)?.saved);
                let document = self.store()?.read_revision(&revision).map_err(storage_error)?;
                let result = match args.format.as_str() {
                    "station_json" => serde_json::to_value(&document).map_err(|_| ApiError::new("internal", "cannot encode station"))?,
                    "codeplug_json" => serde_json::to_value(document.portable_codeplug())
                        .map_err(|_| ApiError::new("internal", "cannot encode codeplug"))?,
                    _ => return Err(ApiError::new("invalid_request", "format must be station_json or codeplug_json")),
                };
                Ok(json!({"format":args.format,"document":result,"revision":revision}))
            }
            "maintenance.import" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    format: String,
                    document: Value,
                    base_revision: RevisionToken,
                }
                let args: Args = decode(args)?;
                let (document, contacts, warnings, host_device) = match args.format.as_str() {
                    "station_json" => {
                        if args.document["schema_version"] != tetra_station::model::DOCUMENT_VERSION {
                            return Err(ApiError::new(
                                "invalid_request",
                                "station_json requires version 2; use the explicit migration format for older programming",
                            ));
                        }
                        let import = tetra_station::import_document(&args.document.to_string()).map_err(storage_error)?;
                        (import.document, import.contacts, import.warnings, import.host_device)
                    }
                    "station_v1_json" => {
                        let import = tetra_station::migrate_document_v1(&args.document.to_string()).map_err(storage_error)?;
                        (import.document, import.contacts, import.warnings, import.host_device)
                    }
                    "legacy_toml" => {
                        let text = args
                            .document
                            .as_str()
                            .ok_or_else(|| ApiError::new("invalid_request", "legacy document must be TOML string"))?;
                        let import = tetra_station::import_legacy(text).map_err(storage_error)?;
                        (import.document, import.contacts, import.warnings, import.host_device)
                    }
                    "codeplug_json" => {
                        if args.document["schema_version"] != tetra_station::model::DOCUMENT_VERSION {
                            return Err(ApiError::new(
                                "invalid_request",
                                "codeplug_json requires version 2; use the explicit migration format for older programming",
                            ));
                        }
                        let portable = tetra_station::import_codeplug(&args.document.to_string()).map_err(storage_error)?;
                        let mut document = self.store()?.read_revision(&args.base_revision).map_err(storage_error)?;
                        document.codeplug = portable.codeplug;
                        (document, portable.contacts, portable.warnings, None)
                    }
                    "codeplug_v1_json" => {
                        let import = tetra_station::migrate_codeplug_v1(&args.document.to_string()).map_err(storage_error)?;
                        let mut document = self.store()?.read_revision(&args.base_revision).map_err(storage_error)?;
                        document.codeplug = import.codeplug;
                        (document, import.contacts, import.warnings, None)
                    }
                    _ => return Err(ApiError::new("invalid_request", "unsupported programming import format")),
                };
                let mut result = self.stage(session, document, args.base_revision)?;
                result["import_warnings"] = json!(warnings);
                result["host_device"] = json!(host_device);
                result["contacts"] = json!(contacts);
                Ok(result)
            }
            "maintenance.backup" => {
                let _: Empty = decode(args)?;
                let id = uuid::Uuid::new_v4().to_string();
                let path = self.backup_path(&id)?;
                if let Some(directory) = path.parent() {
                    std::fs::create_dir_all(directory).map_err(|e| storage_error(e.into()))?;
                }
                let database_bytes = std::fs::metadata(&self.config.storage.database)
                    .map_err(|e| storage_error(e.into()))?
                    .len();
                self.require_headroom(database_bytes.saturating_add(4 * 1024 * 1024))?;
                let backups = self.list_backups()?;
                if backups["backups"].as_array().is_some_and(|backups| backups.len() >= 16) {
                    return Err(ApiError::new("quota_exceeded", "at most 16 station backups"));
                }
                self.store()?.backup(&path).map_err(storage_error)?;
                let bytes = std::fs::metadata(path).map_err(|e| storage_error(e.into()))?.len();
                Ok(json!({"id":id,"bytes":bytes}))
            }
            "maintenance.list_backups" => {
                let _: Empty = decode(args)?;
                self.list_backups()
            }
            "maintenance.restore" | "store.resume_restore" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    id: String,
                    #[serde(default)]
                    allow_disruption: bool,
                }
                let args: Args = decode(args)?;
                let path = self.backup_path(&args.id)?;
                let engine = self.service.supervisor.snapshot();
                if !args.allow_disruption && !matches!(engine.state.as_str(), "stopped" | "fault") {
                    return Err(ApiError::new(
                        "busy",
                        "stop the engine or explicitly authorize disruption before restore",
                    ));
                }
                Store::validate_restore_backup(
                    &self.config.storage.database,
                    &self.config.storage.binding,
                    &path,
                    op == "store.resume_restore",
                )
                .map_err(|error| ApiError::new("invalid_request", format!("backup cannot be restored: {error}")))?;
                self.service.revoke("station restore");
                self.service.supervisor.stop().map_err(|e| ApiError::new("engine_unavailable", e))?;
                let deadline = Instant::now() + Duration::from_secs(4);
                while !matches!(self.service.supervisor.snapshot().state.as_str(), "stopped" | "fault") {
                    if Instant::now() >= deadline {
                        return Err(ApiError::new("busy", "engine did not stop before restore deadline"));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                let original_identity = self.store.as_ref().map(|store| store.identity().clone());
                self.store = None;
                let restored = if op == "store.resume_restore" {
                    Store::resume_restore(&self.config.storage.database, &self.config.storage.binding, &path)
                } else {
                    Store::restore(&self.config.storage.database, &self.config.storage.binding, &path)
                };
                self.store = Some(match restored {
                    Ok(store) => store,
                    Err(error) => {
                        let error = storage_error(error);
                        if let Some(original) = original_identity {
                            match Store::open(&self.config.storage.database, &self.config.storage.binding) {
                                Ok(store)
                                    if store.identity().store_id == original.store_id
                                        && store.identity().recovery_epoch == original.recovery_epoch =>
                                {
                                    self.store = Some(store);
                                    self.refresh_storage();
                                    return Err(ApiError::new(
                                        "invalid_request",
                                        format!("backup restore failed; original store preserved: {}", error.message),
                                    ));
                                }
                                Ok(_) => tracing::error!("Restore failed after station identity changed; explicit recovery is required"),
                                Err(reopen) => tracing::error!("Restore failed and original store could not be reopened: {reopen}"),
                            }
                        }
                        self.unavailable(error.clone());
                        return Err(error);
                    }
                });
                self.current_intent = None;
                self.stages.clear();
                self.refresh_storage();
                self.service.broadcast("configuration", self.service.status());
                let reports_quarantined = self.store()?.report_references_quarantined().map_err(storage_error)?;
                if reports_quarantined {
                    tracing::warn!(
                        "Restored report references are quarantined; explicit context retirement is required before report reuse"
                    );
                }
                Ok(json!({"restored":true,"heads":self.store()?.heads().map_err(storage_error)?,
                    "requires_engine_start":true,"report_references_quarantined":reports_quarantined}))
            }
            _ => self.shared_request(op, args),
        }
    }

    fn create_storage_directories(&self) -> Result<(), ApiError> {
        for path in [&self.config.storage.database, &self.config.storage.binding] {
            if let Some(directory) = path.parent() {
                std::fs::create_dir_all(directory).map_err(|e| storage_error(e.into()))?;
            }
        }
        Ok(())
    }

    fn require_headroom(&self, required: u64) -> Result<(), ApiError> {
        let measurement = self.service.resources.lock().unwrap().disk_free.clone();
        if measurement.age_ms() > 5000 {
            return Err(ApiError::new(
                "disk_space_unavailable",
                "disk-space observation is stale; retry after health refresh",
            ));
        }
        match measurement.value {
            Some(available) if available < required => Err(ApiError::new(
                "disk_full",
                "insufficient observed disk headroom for a durable station write",
            )),
            Some(_) => Ok(()),
            None => Err(ApiError::new(
                "disk_space_unavailable",
                "disk-space observation is unavailable; inspect host.health before writing",
            )),
        }
    }

    fn list_backups(&self) -> ApiResult {
        let directory = self
            .config
            .recovery
            .backup_directory
            .as_ref()
            .ok_or_else(|| ApiError::new("unsupported", "backup directory is not configured"))?;
        let mut backups = Vec::new();
        for item in std::fs::read_dir(directory).map_err(|e| storage_error(e.into()))?.take(256) {
            let item = item.map_err(|e| storage_error(e.into()))?;
            if item.file_type().map_err(|e| storage_error(e.into()))?.is_symlink() {
                continue;
            }
            let path = item.path();
            if path.extension().is_some_and(|extension| extension == "sqlite")
                && let Some(id) = path.file_stem().and_then(|name| name.to_str())
                && uuid::Uuid::parse_str(id).is_ok()
            {
                backups.push(json!({"id":id,"bytes":item.metadata().map_err(|e|storage_error(e.into()))?.len()}));
            }
        }
        backups.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
        Ok(json!({"backups":backups}))
    }

    fn address_book_document(&self) -> Result<StationDocument, ApiError> {
        let engine = self.service.supervisor.snapshot();
        let revision = match engine.active.as_ref().and_then(|active| active.get("revision")) {
            Some(revision) => decode::<RevisionToken>(revision.clone())?,
            None => self.store()?.heads().map_err(storage_error)?.boot_selected,
        };
        self.store()?.read_revision(&revision).map_err(storage_error)
    }

    fn contact_result(&self, record: tetra_station::ContactRecord, document: &StationDocument) -> Value {
        let error = tetra_station::address_book::validate_contact(&record.contact, document)
            .err()
            .map(|error| json!({"code":"route_unavailable","message":error.to_string()}));
        let mut result = json!(record);
        result["route_error"] = json!(error);
        result
    }

    fn shared_request(&mut self, op: &str, args: Value) -> ApiResult {
        use tetra_station::shared::*;
        let encode = |value| Ok::<_, ApiError>(value);
        match op {
            "contacts.list" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    scope: Option<tetra_station::AddressBookScope>,
                    after: Option<String>,
                    limit: Option<u16>,
                }
                let args: Args = decode(args)?;
                let limit = args.limit.unwrap_or(100);
                if limit == 0 || limit > 100 {
                    return Err(ApiError::new("invalid_request", "contact page limit must be 1..100"));
                }
                let page = self
                    .store()?
                    .contacts_page(args.scope.as_ref(), args.after.as_deref(), limit)
                    .map_err(storage_error)?;
                let document = self.address_book_document()?;
                let contacts = page
                    .contacts
                    .into_iter()
                    .map(|record| self.contact_result(record, &document))
                    .collect::<Vec<_>>();
                Ok(json!({"scope":page.scope,"contacts":contacts,"next":page.next}))
            }
            "contacts.get" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    id: String,
                }
                let args: Args = decode(args)?;
                let record = self.store()?.contact(&args.id).map_err(storage_error)?;
                Ok(self.contact_result(record, &self.address_book_document()?))
            }
            "contacts.save" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    scope: tetra_station::AddressBookScope,
                    expected_version: u64,
                    contact: tetra_station::model::Contact,
                }
                let args: Args = decode(args)?;
                let document = self.address_book_document()?;
                let record = self
                    .store_mut()?
                    .save_contact(&args.scope, args.expected_version, &args.contact, &document)
                    .map_err(storage_error)?;
                self.service.broadcast(
                    "contacts.changed",
                    json!({
                        "scope":args.scope,"id":record.contact.id,"version":record.version,"deleted":false
                    }),
                );
                self.history_changed();
                Ok(self.contact_result(record, &document))
            }
            "contacts.delete" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    scope: tetra_station::AddressBookScope,
                    id: String,
                    expected_version: u64,
                }
                let args: Args = decode(args)?;
                let version = self
                    .store_mut()?
                    .delete_contact(&args.scope, &args.id, args.expected_version)
                    .map_err(storage_error)?;
                if let Some(intent) = &mut self.current_intent
                    && intent.selected_contact.as_deref() == Some(args.id.as_str())
                {
                    intent.selected_contact = None;
                }
                let result = json!({"scope":args.scope,"id":args.id,"version":version,"deleted":true});
                self.service.broadcast("contacts.changed", result.clone());
                self.history_changed();
                Ok(result)
            }
            "history.sync" => {
                let _: Empty = decode(args)?;
                encode(json!(self.store()?.sync_status().map_err(storage_error)?))
            }
            "history.page" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    entity: Entity,
                    boundary: Option<PageBoundary>,
                    after: Option<PageKey>,
                    limit: Option<u16>,
                }
                let args: Args = decode(args)?;
                let limit = args.limit.unwrap_or(50);
                if limit == 0 || limit > 100 {
                    return Err(ApiError::new("invalid_request", "history page limit must be 1..100"));
                }
                let request = PageRequest {
                    boundary: args.boundary,
                    after: args.after,
                    limit,
                };
                match args.entity {
                    Entity::Message => encode(json!(self.store()?.messages_page(&request).map_err(storage_error)?)),
                    Entity::Call => encode(json!(self.store()?.calls_page(&request).map_err(storage_error)?)),
                    _ => Err(ApiError::new("invalid_request", "history entity must be message or call")),
                }
            }
            "history.changes" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    cursor: ChangeCursor,
                    limit: Option<u16>,
                }
                let args: Args = decode(args)?;
                let limit = args.limit.unwrap_or(100);
                if limit == 0 || limit > 100 {
                    return Err(ApiError::new("invalid_request", "change limit must be 1..100"));
                }
                encode(json!(self.store()?.changes(&args.cursor, limit).map_err(storage_error)?))
            }
            "history.get" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    entity: Entity,
                    id: String,
                }
                let args: Args = decode(args)?;
                match args.entity {
                    Entity::Message => encode(json!(self.store()?.message(&args.id).map_err(storage_error)?)),
                    Entity::Call => encode(json!(self.store()?.call(&args.id).map_err(storage_error)?)),
                    _ => Err(ApiError::new("invalid_request", "history entity must be message or call")),
                }
            }
            "history.read" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    id: String,
                    expected_version: u64,
                    is_read: bool,
                }
                let args: Args = decode(args)?;
                let result = self
                    .store_mut()?
                    .mark_message_read(&args.id, args.expected_version, args.is_read)
                    .map_err(storage_error)?;
                self.history_changed();
                encode(json!(result))
            }
            "history.delete" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    entity: Entity,
                    id: String,
                    expected_version: u64,
                }
                let args: Args = decode(args)?;
                let result = match args.entity {
                    Entity::Message => json!(
                        self.store_mut()?
                            .delete_message(&args.id, args.expected_version)
                            .map_err(storage_error)?
                    ),
                    Entity::Call => json!(
                        self.store_mut()?
                            .delete_call(&args.id, args.expected_version)
                            .map_err(storage_error)?
                    ),
                    _ => return Err(ApiError::new("invalid_request", "history entity must be message or call")),
                };
                self.history_changed();
                encode(result)
            }
            "history.gaps" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    limit: Option<u16>,
                }
                let limit = decode::<Args>(args)?.limit.unwrap_or(100);
                if limit == 0 || limit > 100 {
                    return Err(ApiError::new("invalid_request", "gap limit must be 1..100"));
                }
                encode(json!({"gaps":self.store()?.recording_gaps(limit).map_err(storage_error)?}))
            }
            "messages.submit" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    submission_key: SubmissionKey,
                    destination: u32,
                    #[serde(default)]
                    group: bool,
                    pid: u8,
                    payload: Vec<u8>,
                    bit_length: u32,
                    delivery_report_request: Option<ReportRequest>,
                }
                let args: Args = decode(args)?;
                if args.group && args.delivery_report_request.is_some_and(|request| request != ReportRequest::None) {
                    return Err(ApiError::new(
                        "unsupported",
                        "individual delivery/read reporting is not supported for group submissions",
                    ));
                }
                if args.destination == 0 || args.destination > 0xff_ffff || args.bit_length > 2023 || args.pid < 128 {
                    return Err(ApiError::new(
                        "validation_failed",
                        "SDS-TL requires SSI 1..16777215, PID 128..255, and at most 2023 user-data bits",
                    ));
                }
                let body = MessageBody {
                    kind: MessageKind::SdsTl,
                    sds_reference: None,
                    report_status: None,
                    delivery_report_request: args.delivery_report_request,
                    peer: None,
                    destination: Some(args.destination),
                    group: args.group,
                    mcc: None,
                    mnc: None,
                    pid: Some(args.pid),
                    payload: args.payload,
                    bit_length: args.bit_length,
                    observed: super::history::time(&self.service, ipc::monotonic_ms()),
                };
                let message = self
                    .store_mut()?
                    .submit_outgoing(&args.submission_key, &body)
                    .map_err(storage_error)?;
                self.history_changed();
                encode(json!(message))
            }
            "messages.cancel" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    id: String,
                }
                let args: Args = decode(args)?;
                let observed = super::history::time(&self.service, ipc::monotonic_ms());
                let message = self.store_mut()?.cancel_outgoing(&args.id, &observed).map_err(storage_error)?;
                self.history_changed();
                encode(json!(message))
            }
            "messages.attempts" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    id: String,
                }
                let args: Args = decode(args)?;
                encode(json!({"attempts":self.store()?.attempts(&args.id).map_err(storage_error)?}))
            }
            "messages.retry" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    id: String,
                    acknowledge_duplicate_risk: bool,
                }
                let args: Args = decode(args)?;
                let observed = super::history::time(&self.service, ipc::monotonic_ms());
                let message = self
                    .store_mut()?
                    .queue_retry(&args.id, args.acknowledge_duplicate_risk, &observed)
                    .map_err(storage_error)?;
                self.history_changed();
                encode(json!(message))
            }
            "operator.read" => {
                let _: Empty = decode(args)?;
                encode(json!(self.store()?.operator_state().map_err(storage_error)?))
            }
            "operator.update" => {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Args {
                    expected_version: u64,
                    state: OperatorState,
                }
                let args: Args = decode(args)?;
                let engine = self.service.supervisor.snapshot();
                if matches!(engine.state.as_str(), "starting" | "stopping") || engine.applying.is_some() {
                    return Err(ApiError::new(
                        "busy",
                        "operator intent cannot change during an engine lifecycle operation",
                    ));
                }
                let revision = match engine
                    .applying
                    .as_ref()
                    .or(engine.active.as_ref())
                    .and_then(|state| state.get("revision"))
                {
                    Some(revision) => decode::<RevisionToken>(revision.clone())?,
                    None => self.store()?.heads().map_err(storage_error)?.boot_selected,
                };
                let document = self.store()?.read_revision(&revision).map_err(storage_error)?;
                self.store()?
                    .validate_operator_state(&args.state, &document)
                    .map_err(storage_error)?;
                let intent = runtime_intent(&document, &args.state, self.target.max_initial_groups)?;
                let record = self
                    .store_mut()?
                    .update_operator(args.expected_version, &args.state, &document)
                    .map_err(storage_error)?;
                self.history_changed();
                let engine = self.service.supervisor.snapshot();
                match self.service.supervisor.set_intent(intent) {
                    Err(reason) if engine.state == "ready" => {
                        let mut error = ApiError::new("busy", format!("operator intent saved, but radio admission failed: {reason}"));
                        error.details = Some(json!({"operator":record,"intent_saved":true}));
                        Err(error)
                    }
                    Err(reason) => {
                        self.current_intent = Some(args.state);
                        let mut value = json!(record);
                        value["radio_admission"] =
                            json!({"state":"pending_next_start","reason":reason,"network_affiliation_confirmed":false});
                        encode(value)
                    }
                    Ok(()) => {
                        self.current_intent = Some(args.state);
                        let mut value = json!(record);
                        value["radio_admission"] = json!({"state":"accepted","network_affiliation_confirmed":false});
                        encode(value)
                    }
                }
            }
            "maintenance.retain" => {
                let policy: RetentionPolicy = decode(args)?;
                let result = self.store_mut()?.retain(&policy).map_err(storage_error)?;
                self.history_changed();
                encode(json!(result))
            }
            _ => Err(ApiError::new(
                "unsupported",
                format!("operation {op} is not available in this host catalog"),
            )),
        }
    }
}

fn changed_paths(before: &Value, after: &Value) -> Vec<String> {
    fn visit(before: &Value, after: &Value, path: &str, output: &mut Vec<String>) {
        if before == after || output.len() >= 256 {
            return;
        }
        if let (Some(a), Some(b)) = (before.as_object(), after.as_object()) {
            let keys = a.keys().chain(b.keys()).collect::<std::collections::BTreeSet<_>>();
            for key in keys {
                visit(
                    a.get(key).unwrap_or(&Value::Null),
                    b.get(key).unwrap_or(&Value::Null),
                    &format!("{path}.{key}"),
                    output,
                );
            }
        } else {
            output.push(path.into());
        }
    }

    let mut output = Vec::new();
    visit(before, after, "$", &mut output);
    output
}

fn runtime_intent(
    document: &StationDocument,
    state: &tetra_station::shared::OperatorState,
    max_groups: usize,
) -> Result<tetra_entities::net_control::channel::HostOperatorIntent, ApiError> {
    tetra_station::shared::validate_operator(state, document).map_err(storage_error)?;
    let cp = &document.codeplug;
    let manual_groups = state
        .manual_talkgroups
        .iter()
        .chain(state.selected_talkgroup.iter())
        .map(|id| {
            cp.talkgroups
                .iter()
                .find(|group| &group.id == id)
                .map(|group| group.gssi)
                .ok_or_else(|| ApiError::new("validation_failed", "manual talkgroup no longer exists"))
        })
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?
        .into_iter()
        .collect();
    let mut groups = cp
        .startup
        .raw_attach_groups
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    for id in cp
        .startup
        .attach_talkgroups
        .iter()
        .chain(&state.manual_talkgroups)
        .chain(state.selected_talkgroup.iter())
    {
        let group = cp
            .talkgroups
            .iter()
            .find(|group| &group.id == id)
            .ok_or_else(|| ApiError::new("validation_failed", "operator group no longer exists"))?;
        groups.insert(group.gssi);
    }
    for id in &state.enabled_scanlists {
        let list = cp
            .scanlists
            .iter()
            .find(|list| &list.id == id)
            .ok_or_else(|| ApiError::new("validation_failed", "operator scanlist no longer exists"))?;
        for id in &list.talkgroups {
            let group = cp
                .talkgroups
                .iter()
                .find(|group| &group.id == id)
                .ok_or_else(|| ApiError::new("validation_failed", "operator scanlist has a deleted group"))?;
            groups.insert(group.gssi);
        }
    }
    if groups.len() > max_groups.min(63) {
        return Err(ApiError::new(
            "validation_failed",
            format!("current receive groups exceed the configured limit of {}", max_groups.min(63)),
        ));
    }
    Ok(tetra_entities::net_control::channel::HostOperatorIntent {
        enabled_scanlists: state.enabled_scanlists.clone(),
        manual_groups,
        manual_selection: state.selection_mode == tetra_station::shared::SelectionMode::Manual,
    })
}
