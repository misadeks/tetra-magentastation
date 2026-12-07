//! Clear-mode TAA1 authentication, TS 100 392-7 V4.2.1 clauses 4.1/4.4 and annexes A/C.
//! Keys are caller-owned. Authentication does not enable encryption or grant registration.

mod crypto;
use super::Error;
pub use crypto::Key;
use subtle::ConstantTimeEq;
use tetra_ms_types::bits::{BitView, PackedBits};

/// Thirty seconds, rounded up to recovered 85/6 ms downlink slots.
pub const T354_SLOTS: u32 = 2118;

#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub key: &'a Key,
    pub nonce: [u8; 10],
    pub authenticate_network: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    NotConfigured,
    Rejected,
    InvalidResponse,
    MutualUnavailable,
    Timeout,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub ms_authenticated: bool,
    pub network_authenticated: bool,
    pub pending: bool,
    pub failure: Option<Failure>,
}

#[derive(Clone, Copy)]
enum Phase {
    Idle,
    NetworkResponse,
    MsResult,
    FinalMsResult,
    LocationAccept,
}

#[derive(Clone, Copy)]
/// Optional caller-owned state keeps the clear-mode core and C ABI storage unchanged.
pub struct State {
    phase: Phase,
    remaining: u32,
    during_registration: bool,
    mutual: bool,
    nonce: [u8; 10],
    seed: [u8; 10],
    challenge: [u8; 10],
    expected: [u8; 4],
    status: Status,
    previous: Status,
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

const _: () = assert!(core::mem::size_of::<State>() <= 128);

pub(crate) struct Outcome {
    pub send: Option<PackedBits>,
    pub failure: Option<Failure>,
}

#[derive(Clone, Copy)]
pub(crate) enum Message {
    Demand {
        challenge: [u8; 10],
        seed: [u8; 10],
    },
    Response {
        seed: [u8; 10],
        response: [u8; 4],
        challenge: Option<[u8; 10]>,
    },
    Result {
        accepted: bool,
        response: Option<[u8; 4]>,
    },
    Reject,
}

struct Reader<'a> {
    bits: BitView<'a>,
    position: u16,
}
impl Reader<'_> {
    fn read(&mut self, width: u8) -> Result<u32, Error> {
        let value = self.bits.read(self.position, width)?;
        self.position += u16::from(width);
        Ok(value)
    }
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let mut value = [0; N];
        for byte in &mut value {
            *byte = self.read(8)? as u8;
        }
        Ok(value)
    }
    fn end(&mut self, optional: bool) -> Result<(), Error> {
        if optional && self.read(1)? != 0 {
            if self.read(1)? != 1 || self.read(4)? != 15 {
                return Err(Error::InvalidPdu);
            }
            let length = self.read(11)? as u16;
            self.bits.window(self.position, length)?;
            self.position += length;
            if self.read(1)? != 0 {
                return Err(Error::InvalidPdu);
            }
        }
        if self.position != self.bits.len() {
            return Err(Error::InvalidPdu);
        }
        Ok(())
    }
}

pub(crate) fn decode(bits: BitView<'_>) -> Result<Message, Error> {
    let mut r = Reader { bits, position: 0 };
    if r.read(4)? != 1 {
        return Err(Error::InvalidPdu);
    }
    let kind = r.read(2)?;
    let message = match kind {
        0 => Message::Demand {
            challenge: r.bytes()?,
            seed: r.bytes()?,
        },
        1 => {
            let seed = r.bytes()?;
            let response = r.bytes()?;
            let challenge = if r.read(1)? != 0 { Some(r.bytes()?) } else { None };
            Message::Response { seed, response, challenge }
        }
        2 => {
            let accepted = r.read(1)? != 0;
            let response = if r.read(1)? != 0 { Some(r.bytes()?) } else { None };
            Message::Result { accepted, response }
        }
        3 => {
            if r.read(3)? != 0 {
                return Err(Error::InvalidPdu);
            }
            Message::Reject
        }
        _ => unreachable!(),
    };
    r.end(kind != 3)?;
    Ok(message)
}

pub(crate) fn registration_result(bits: BitView<'_>, security: bool) -> Result<Message, Error> {
    let mut r = Reader { bits, position: 0 };
    let accepted = r.read(1)? != 0;
    let flags = r.read(if security { 5 } else { 2 })?;
    if flags != 0 {
        return Err(Error::UnsupportedSecurityElement);
    }
    r.end(false)?;
    Ok(Message::Result { accepted, response: None })
}

fn bytes<const N: usize>(bits: &mut PackedBits, value: &[u8; N]) -> Result<(), Error> {
    for byte in value {
        bits.push(8, u32::from(*byte))?;
    }
    Ok(())
}
fn demand(nonce: &[u8; 10]) -> Result<PackedBits, Error> {
    let mut bits = PackedBits::new();
    bits.push(6, 0)?;
    bytes(&mut bits, nonce)?;
    bits.push(1, 0)?;
    Ok(bits)
}
fn response(res: &[u8; 4], nonce: Option<&[u8; 10]>) -> Result<PackedBits, Error> {
    let mut bits = PackedBits::new();
    bits.push(6, 1)?;
    bytes(&mut bits, res)?;
    bits.push(1, u32::from(nonce.is_some()))?;
    if let Some(nonce) = nonce {
        bytes(&mut bits, nonce)?;
    }
    bits.push(1, 0)?;
    Ok(bits)
}
fn result(accepted: bool, res: Option<&[u8; 4]>) -> Result<PackedBits, Error> {
    let mut bits = PackedBits::new();
    bits.push(6, 2)?;
    bits.push(1, u32::from(accepted))?;
    bits.push(1, u32::from(res.is_some()))?;
    if let Some(res) = res {
        bytes(&mut bits, res)?;
    }
    bits.push(1, 0)?;
    Ok(bits)
}
fn reject() -> Result<PackedBits, Error> {
    let mut bits = PackedBits::new();
    bits.push(6, 3)?;
    bits.push(3, 0)?;
    Ok(bits)
}

impl State {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Idle,
            remaining: 0,
            during_registration: false,
            mutual: false,
            nonce: [0; 10],
            seed: [0; 10],
            challenge: [0; 10],
            expected: [0; 4],
            status: Status {
                ms_authenticated: false,
                network_authenticated: false,
                pending: false,
                failure: None,
            },
            previous: Status {
                ms_authenticated: false,
                network_authenticated: false,
                pending: false,
                failure: None,
            },
        }
    }
    pub(crate) fn pending(&self) -> bool {
        !matches!(self.phase, Phase::Idle)
    }
    pub(crate) fn accepts_location(&self) -> bool {
        matches!(self.phase, Phase::Idle | Phase::LocationAccept)
    }
    pub(crate) fn remaining(&self) -> u32 {
        self.remaining
    }
    pub fn status(&self) -> Status {
        Status {
            pending: self.pending(),
            ..self.status
        }
    }
    pub(crate) fn clear(&mut self) {
        *self = Self::new();
    }
    pub(crate) fn cancel(&mut self, failure: Failure) {
        let previous = self.previous;
        *self = Self::new();
        self.status = Status {
            pending: false,
            failure: Some(failure),
            ..previous
        };
    }
    fn begin(&mut self, registering: bool) {
        if !self.pending() {
            self.previous = self.status;
        }
        self.remaining = T354_SLOTS;
        self.during_registration = registering;
        self.status.failure = None;
    }
    fn complete(&mut self, ms: bool, network: bool) {
        self.status = Status {
            ms_authenticated: ms,
            network_authenticated: network,
            pending: false,
            failure: None,
        };
        self.nonce = [0; 10];
        self.seed = [0; 10];
        self.challenge = [0; 10];
        self.expected = [0; 4];
        self.phase = if self.during_registration {
            Phase::LocationAccept
        } else {
            Phase::Idle
        };
        if !self.pending() {
            self.remaining = 0;
        }
    }
    pub(crate) fn location_accepted(&mut self) {
        self.phase = Phase::Idle;
        self.remaining = 0;
        self.during_registration = false;
    }
    pub(crate) fn start(&mut self, context: Context<'_>) -> Result<PackedBits, Error> {
        let sdu = demand(&context.nonce)?;
        self.begin(true);
        self.phase = Phase::NetworkResponse;
        self.nonce = context.nonce;
        Ok(sdu)
    }
    pub(crate) fn tick(&mut self) -> bool {
        if !self.pending() {
            return false;
        }
        self.remaining = self.remaining.saturating_sub(1);
        if self.remaining != 0 {
            return false;
        }
        self.cancel(Failure::Timeout);
        true
    }
    pub(crate) fn receive(&mut self, message: Message, context: Option<Context<'_>>, registering: bool) -> Result<Outcome, Error> {
        let Some(context) = context else {
            if matches!(message, Message::Demand { .. }) {
                self.status.failure = Some(Failure::NotConfigured);
            }
            return Ok(Outcome {
                send: if matches!(message, Message::Demand { .. }) {
                    Some(reject()?)
                } else {
                    None
                },
                failure: None,
            });
        };
        let mut outcome = Outcome { send: None, failure: None };
        match message {
            Message::Demand { challenge, seed } => {
                let repeated = matches!(self.phase, Phase::MsResult) && self.seed == seed && self.challenge == challenge;
                let nonce = if repeated { self.nonce } else { context.nonce };
                let res = crypto::response(context.key, &seed, &challenge, false);
                outcome.send = Some(response(&res, context.authenticate_network.then_some(&nonce))?);
                if !repeated {
                    self.begin(registering);
                    self.phase = Phase::MsResult;
                    self.mutual = context.authenticate_network;
                    self.nonce = nonce;
                    self.seed = seed;
                    self.challenge = challenge;
                    self.expected = if self.mutual {
                        crypto::response(context.key, &seed, &nonce, true)
                    } else {
                        [0; 4]
                    };
                }
            }
            Message::Response {
                seed,
                response: peer,
                challenge,
            } if matches!(self.phase, Phase::NetworkResponse) => {
                let expected = crypto::response(context.key, &seed, &self.nonce, true);
                if !bool::from(expected.ct_eq(&peer)) {
                    outcome.send = Some(result(false, None)?);
                    outcome.failure = Some(Failure::InvalidResponse);
                } else {
                    let res = challenge.map(|challenge| crypto::response(context.key, &seed, &challenge, false));
                    outcome.send = Some(result(true, res.as_ref())?);
                    if challenge.is_some() {
                        self.phase = Phase::FinalMsResult;
                    } else {
                        self.complete(false, true);
                    }
                }
            }
            Message::Result { accepted, response: peer } if matches!(self.phase, Phase::MsResult | Phase::FinalMsResult) => {
                if !accepted {
                    outcome.failure = Some(Failure::Rejected);
                } else if matches!(self.phase, Phase::FinalMsResult) {
                    if peer.is_some() {
                        return Err(Error::InvalidPdu);
                    }
                    self.complete(true, true);
                } else if self.mutual {
                    if let Some(peer) = peer {
                        let valid = bool::from(self.expected.ct_eq(&peer));
                        outcome.send = Some(result(valid, None)?);
                        if valid {
                            self.complete(true, true);
                        } else {
                            outcome.failure = Some(Failure::InvalidResponse);
                        }
                    } else {
                        outcome.failure = Some(Failure::MutualUnavailable);
                    }
                } else {
                    if peer.is_some() {
                        return Err(Error::InvalidPdu);
                    }
                    self.complete(true, false);
                }
            }
            Message::Reject if self.pending() => outcome.failure = Some(Failure::Rejected),
            _ => {}
        }
        if let Some(failure) = outcome.failure {
            self.cancel(failure);
        }
        Ok(outcome)
    }
}
