use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};

use tetra_config::magentastation::SharedConfig;
use tetra_core::{TdmaTime, tetra_entities::TetraEntity};
use tetra_entities::{MessageQueue, MessageRouter, TetraEntityTrait};
use tetra_saps::SapMsg;

#[path = "common/default_stack.rs"]
mod default_stack;

struct OfflineProbe {
    running: Arc<AtomicBool>,
    ticks: Arc<AtomicU32>,
    polls: Arc<AtomicU32>,
}

impl TetraEntityTrait for OfflineProbe {
    fn entity(&self) -> TetraEntity {
        TetraEntity::Mm
    }

    fn rx_prim(&mut self, _: &mut MessageQueue, _: SapMsg) {}

    fn tick_start(&mut self, _: &mut MessageQueue, _: TdmaTime) {
        self.ticks.fetch_add(1, Ordering::Relaxed);
    }

    fn tick_end(&mut self, _: &mut MessageQueue, _: TdmaTime) -> bool {
        self.ticks.fetch_add(1, Ordering::Relaxed);
        false
    }

    fn drive_offline_control(&mut self, _: &mut MessageQueue) {
        self.polls.fetch_add(1, Ordering::Relaxed);
        self.running.store(false, Ordering::Relaxed);
    }
}

#[test]
fn no_phy_services_offline_control_without_advancing_protocol_time() {
    let cfg = SharedConfig::from_parts(default_stack::default_test_config_ms(), None);
    let mut router = MessageRouter::new(cfg);
    let running = Arc::new(AtomicBool::new(true));
    let ticks = Arc::new(AtomicU32::new(0));
    let polls = Arc::new(AtomicU32::new(0));
    router.register_entity(Box::new(OfflineProbe {
        running: running.clone(),
        ticks: ticks.clone(),
        polls: polls.clone(),
    }));
    router.run_stack(None, Some(running));
    assert_eq!(polls.load(Ordering::Relaxed), 1);
    assert_eq!(ticks.load(Ordering::Relaxed), 0);
}

struct ActiveCallProbe;

impl TetraEntityTrait for ActiveCallProbe {
    fn entity(&self) -> TetraEntity {
        TetraEntity::Cmce
    }

    fn has_active_calls(&self) -> bool {
        true
    }

    fn rx_prim(&mut self, _: &mut MessageQueue, _: SapMsg) {}
}

#[test]
fn router_blocks_manual_retune_when_cmce_reports_an_active_call() {
    use tetra_entities::{
        management::{ManagementCommand, ManagementResponse},
        mm::mm_ms::MmMs,
        net_control::{ControlCommand, ControlResponse, channel::make_control_link},
    };

    let cfg = SharedConfig::from_parts(default_stack::default_test_config_ms(), None);
    let (dispatcher, endpoint) = make_control_link();
    let mut router = MessageRouter::new(cfg.clone());
    router.register_entity(Box::new(ActiveCallProbe));
    router.register_entity(Box::new(MmMs::new(cfg, None, Some(endpoint))));
    dispatcher.send(ControlCommand::Management(ManagementCommand::StartCellScan { handle: 11 }));
    router.tick_start();
    assert!(matches!(
        dispatcher.try_recv_response(),
        Some(ControlResponse::Management(ManagementResponse::Ack {
            handle: 11,
            accepted: false,
            ..
        }))
    ));
    assert_eq!(router.get_msgqueue_len(), 0, "active-call rejection cannot enqueue a retune");
}

#[test]
fn operator_survey_outcomes_keep_start_and_stop_correlations() {
    use tetra_config::magentastation::CfgFrequencyList;
    use tetra_core::control::{OperatorAction, OperatorStatus, SurveyPhase};
    use tetra_entities::{
        management::ManagementCommand,
        mle::mle_ms::MleMs,
        mm::mm_ms::MmMs,
        net_control::{ControlCommand, channel::make_control_link},
    };

    let mut config = default_stack::default_test_config_ms();
    config.codeplug.frequency_lists = vec![CfgFrequencyList {
        name: "survey".to_string(),
        frequencies: vec![439_825_000],
        ..Default::default()
    }];
    let cfg = SharedConfig::from_parts(config, None);
    let (dispatcher, endpoint) = make_control_link();
    let mut router = MessageRouter::new(cfg.clone());
    router.register_entity(Box::new(MmMs::new(cfg.clone(), None, Some(endpoint))));
    router.register_entity(Box::new(MleMs::new(cfg.clone())));

    dispatcher.send(ControlCommand::Management(ManagementCommand::StartCellScan { handle: 71 }));
    router.tick_start();
    router.deliver_all_messages();
    assert_eq!(cfg.state_read().survey.phase, SurveyPhase::Running);

    dispatcher.send(ControlCommand::Management(ManagementCommand::StopCellScan { handle: 72 }));
    router.tick_start();
    router.deliver_all_messages();
    assert_eq!(cfg.state_read().survey.phase, SurveyPhase::Cancelled);
    let (outcomes, dropped) = cfg.take_operator_outcomes();
    assert_eq!(dropped, 0);
    assert!(outcomes.iter().any(|outcome| {
        outcome.context.handle == 71 && outcome.action == OperatorAction::StartSurvey && outcome.status == OperatorStatus::Cancelled
    }));
    assert!(outcomes.iter().any(|outcome| {
        outcome.context.handle == 72 && outcome.action == OperatorAction::StopSurvey && outcome.status == OperatorStatus::Completed
    }));
}
