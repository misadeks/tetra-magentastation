use std::{
    net::{IpAddr, SocketAddr},
    str::FromStr,
    sync::{Arc, Mutex},
    time::Duration,
};

use mdns_sd::{DaemonEvent, IfKind, ServiceDaemon, ServiceInfo};
use serde_json::{Value, json};
use tetra_station::bootstrap::ManagementConfig;
use tungstenite::http::uri::Authority;

use super::service::PROTOCOL;

pub const SERVICE_TYPE: &str = "_magentastation._tcp.local.";

struct Advertisement {
    info: ServiceInfo,
    interface: IfKind,
    authority: String,
}

pub struct Discovery {
    daemon: Option<ServiceDaemon>,
    events: Option<mdns_sd::Receiver<DaemonEvent>>,
    fullname: Option<String>,
    status: Arc<Mutex<Value>>,
}

impl Discovery {
    pub fn start(config: &ManagementConfig, bound: SocketAddr, lifetime: &str, status: Arc<Mutex<Value>>) -> Self {
        let mut discovery = Self {
            daemon: None,
            events: None,
            fullname: None,
            status,
        };
        if !config.discovery.enabled || bound.ip().is_loopback() {
            *discovery.status.lock().unwrap() = json!({
                "state":"disabled",
                "reason":if !config.discovery.enabled {"disabled in host configuration"} else {"listener is loopback-only"},
                "service_type":SERVICE_TYPE
            });
            return discovery;
        }
        let result = (|| {
            let advertisement = advertisement(config, bound, lifetime)?;
            *discovery.status.lock().unwrap() = json!({
                "state":"starting","reason":null,"service_type":SERVICE_TYPE,
                "name":config.discovery.name,"authority":advertisement.authority,
                "port":bound.port(),"tls":config.tls.is_some()
            });
            discovery.activate(advertisement, mdns_sd::MDNS_PORT)?;
            discovery.status.lock().unwrap()["state"] = json!("running");
            Ok::<_, String>(())
        })();
        if let Err(error) = result {
            discovery.failure(error);
            discovery.stop_daemon();
        }
        discovery
    }

    fn activate(&mut self, advertisement: Advertisement, port: u16) -> Result<(), String> {
        self.daemon = Some(ServiceDaemon::new_with_port(port).map_err(|error| error.to_string())?);
        let daemon = self.daemon.as_ref().unwrap();
        self.events = Some(daemon.monitor().map_err(|error| error.to_string())?);
        daemon.disable_interface(IfKind::All).map_err(|error| error.to_string())?;
        daemon
            .enable_interface(advertisement.interface.clone())
            .map_err(|error| error.to_string())?;
        if !matches!(advertisement.interface, IfKind::LoopbackV4 | IfKind::LoopbackV6) {
            daemon
                .disable_interface(vec![IfKind::LoopbackV4, IfKind::LoopbackV6])
                .map_err(|error| error.to_string())?;
        }
        daemon.set_ip_check_interval(2).map_err(|error| error.to_string())?;
        let fullname = advertisement.info.get_fullname().to_owned();
        daemon.register(advertisement.info).map_err(|error| error.to_string())?;
        self.fullname = Some(fullname);
        Ok(())
    }

    pub fn poll(&mut self) {
        for _ in 0..16 {
            let Some(events) = &self.events else {
                break;
            };
            match events.try_recv() {
                Ok(DaemonEvent::Error(error)) => self.failure(error.to_string()),
                Ok(DaemonEvent::NameChange(change)) => tracing::info!(?change, "mDNS name conflict resolved"),
                Ok(_) => {}
                Err(mdns_sd::TryRecvError::Empty) => break,
                Err(mdns_sd::TryRecvError::Disconnected) => {
                    self.events = None;
                    self.failure("mDNS daemon event channel closed".into());
                    break;
                }
            }
        }
    }

    fn failure(&self, reason: String) {
        tracing::warn!(%reason, "mDNS discovery unavailable; configured API endpoint remains usable");
        let mut status = self.status.lock().unwrap();
        status["state"] = json!("error");
        status["reason"] = json!(reason);
        status["service_type"] = json!(SERVICE_TYPE);
    }

    fn stop_daemon(&mut self) {
        let Some(daemon) = self.daemon.take() else {
            return;
        };
        if let Some(fullname) = self.fullname.take() {
            match daemon.unregister(&fullname) {
                Ok(reply) => {
                    if let Err(error) = reply.recv_timeout(Duration::from_secs(1)) {
                        tracing::warn!(%error, "mDNS service withdrawal was not acknowledged");
                    }
                }
                Err(error) => tracing::warn!(%error, "cannot withdraw mDNS service"),
            }
        }
        match daemon.shutdown() {
            Ok(reply) => {
                if let Err(error) = reply.recv_timeout(Duration::from_secs(1)) {
                    tracing::warn!(%error, "mDNS shutdown was not acknowledged");
                }
            }
            Err(error) => tracing::warn!(%error, "cannot shut down mDNS daemon"),
        }
        self.events = None;
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop_daemon();
    }
}

fn endpoint(config: &ManagementConfig, bound: SocketAddr) -> Result<(String, Option<IpAddr>, String), String> {
    let candidates: Vec<_> = match &config.discovery.authority {
        Some(authority) => {
            if !config
                .served_authorities
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(authority))
            {
                return Err("discovery authority is not an allowed served authority".into());
            }
            vec![authority]
        }
        None => config.served_authorities.iter().collect(),
    };
    for candidate in candidates {
        if candidate.len() + "authority=".len() > 255 {
            continue;
        }
        let Ok(authority) = Authority::from_str(candidate) else {
            continue;
        };
        if authority.port().is_some() && authority.port_u16().is_none() {
            continue;
        }
        let port = authority.port_u16().unwrap_or(if config.tls.is_some() { 443 } else { 80 });
        if port != bound.port() {
            continue;
        }
        let host = authority.host().trim_start_matches('[').trim_end_matches(']');
        if host.eq_ignore_ascii_case("localhost") || host.trim_end_matches('.').eq_ignore_ascii_case("localhost") {
            continue;
        }
        let address = host.parse::<IpAddr>().ok();
        if let Some(address) = address {
            if address.is_loopback()
                || address.is_unspecified()
                || address.is_multicast()
                || matches!(address, IpAddr::V4(address) if address.is_broadcast())
                || address.is_ipv4() != bound.ip().is_ipv4()
                || !bound.ip().is_unspecified() && address != bound.ip()
            {
                continue;
            }
        } else if host.is_empty() || host.contains(['*', '@']) {
            continue;
        }
        return Ok((candidate.clone(), address, host.to_owned()));
    }
    Err("no served authority reaches the listener; configure management.discovery.authority with its host and port".into())
}

fn advertisement(config: &ManagementConfig, bound: SocketAddr, lifetime: &str) -> Result<Advertisement, String> {
    let (authority, authority_ip, host) = endpoint(config, bound)?;
    let address = authority_ip.or_else(|| (!bound.ip().is_unspecified()).then_some(bound.ip()));
    let interface = match address {
        Some(address) => IfKind::Addr(address),
        None if bound.ip().is_ipv4() => IfKind::IPv4,
        None => IfKind::IPv6,
    };
    let hostname = if authority_ip.is_none() && host.trim_end_matches('.').to_ascii_lowercase().ends_with(".local") {
        format!("{}.", host.trim_end_matches('.'))
    } else {
        let suffix: String = lifetime.chars().filter(char::is_ascii_alphanumeric).take(24).collect();
        format!("ms-{suffix}.local.")
    };
    let properties = [
        ("api", "1"),
        ("protocol", PROTOCOL),
        ("path", "/ms"),
        ("tls", if config.tls.is_some() { "1" } else { "0" }),
        ("authority", authority.as_str()),
    ];
    if properties.iter().any(|(key, value)| key.len() + 1 + value.len() > 255) {
        return Err("discovery TXT property exceeds 255 bytes".into());
    }
    let addresses: Vec<_> = address.into_iter().collect();
    let mut info = ServiceInfo::new(
        SERVICE_TYPE,
        &config.discovery.name,
        &hostname,
        addresses.as_slice(),
        bound.port(),
        properties.as_slice(),
    )
    .map_err(|error| error.to_string())?;
    if addresses.is_empty() {
        info = info.enable_addr_auto();
    }
    info.set_interfaces(vec![interface.clone()]);
    info.set_host_ttl(120).map_err(|error| error.to_string())?;
    info.set_other_ttl(120).map_err(|error| error.to_string())?;
    Ok(Advertisement {
        info,
        interface,
        authority,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetra_station::bootstrap::{DiscoveryConfig, TlsConfig};

    fn config() -> ManagementConfig {
        ManagementConfig {
            bind: "0.0.0.0".parse().unwrap(),
            port: 9100,
            editor_enabled: true,
            allow_insecure_http: false,
            allow_unauthenticated: false,
            allowed_origins: vec!["https://station.local:9100".into()],
            served_authorities: vec!["station.local:9100".into()],
            token_file: Some("private-token".into()),
            tls: Some(TlsConfig {
                certificate_file: "private-certificate".into(),
                private_key_file: "private-key".into(),
            }),
            discovery: DiscoveryConfig::default(),
        }
    }

    #[test]
    fn service_advertises_only_endpoint_metadata_and_uses_dynamic_addresses() {
        let config = config();
        let service = advertisement(&config, "0.0.0.0:9100".parse().unwrap(), "host-lifetime").unwrap();
        assert_eq!(service.info.get_type(), SERVICE_TYPE);
        assert_eq!(service.info.get_hostname(), "station.local.");
        assert_eq!(service.info.get_port(), 9100);
        assert!(service.info.is_addr_auto());
        assert!(service.info.get_addresses().is_empty());
        assert!(matches!(service.interface, IfKind::IPv4));
        assert_eq!(service.info.get_properties().len(), 5);
        for (key, value) in [
            ("api", "1"),
            ("protocol", PROTOCOL),
            ("path", "/ms"),
            ("tls", "1"),
            ("authority", "station.local:9100"),
        ] {
            assert_eq!(service.info.get_property_val_str(key), Some(value));
        }
        let text = format!("{:?}", service.info.get_properties());
        assert!(!text.contains("private-"));
    }

    #[test]
    fn concrete_bind_and_numeric_authority_do_not_publish_other_addresses() {
        let mut config = config();
        config.served_authorities = vec!["192.0.2.3:9100".into(), "192.0.2.4:9100".into()];
        let service = advertisement(&config, "192.0.2.4:9100".parse().unwrap(), "host-lifetime").unwrap();
        assert_eq!(service.authority, "192.0.2.4:9100");
        assert_eq!(
            service.info.get_addresses(),
            &std::collections::HashSet::from(["192.0.2.4".parse().unwrap()])
        );
        assert!(!service.info.is_addr_auto());
        assert!(
            matches!(service.interface, IfKind::Addr(address) if address == config.served_authorities[1].parse::<SocketAddr>().unwrap().ip())
        );
    }

    #[test]
    fn authority_must_match_port_family_and_existing_allowlist() {
        let mut config = config();
        config.served_authorities = vec!["localhost:9100".into(), "[2001:db8::1]:9100".into(), "station.local:443".into()];
        assert!(advertisement(&config, "0.0.0.0:9100".parse().unwrap(), "test").is_err());
        config.discovery.authority = Some("untrusted.local:9100".into());
        assert!(advertisement(&config, "0.0.0.0:9100".parse().unwrap(), "test").is_err());
        config.served_authorities.push("station.local:9100".into());
        config.discovery.authority = Some("station.local:9100".into());
        assert!(advertisement(&config, "0.0.0.0:9100".parse().unwrap(), "test").is_ok());
    }

    #[test]
    fn wildcard_ipv6_uses_ipv6_interfaces_and_compatible_metadata() {
        let config = config();
        let service = advertisement(&config, "[::]:9100".parse().unwrap(), "test").unwrap();
        assert!(matches!(service.interface, IfKind::IPv6));
        assert!(service.info.is_addr_auto());
    }

    #[test]
    fn disabled_and_loopback_listeners_do_not_create_a_daemon() {
        let mut config = config();
        let status = Arc::new(Mutex::new(json!({})));
        let discovery = Discovery::start(&config, "127.0.0.1:9100".parse().unwrap(), "test", status.clone());
        assert!(discovery.daemon.is_none());
        assert_eq!(status.lock().unwrap()["state"], "disabled");
        config.discovery.enabled = false;
        let discovery = Discovery::start(&config, "0.0.0.0:9100".parse().unwrap(), "test", status.clone());
        assert!(discovery.daemon.is_none());
        assert_eq!(status.lock().unwrap()["reason"], "disabled in host configuration");
    }

    #[test]
    fn unusable_endpoint_reports_discovery_error_without_failing_the_host() {
        let mut config = config();
        config.served_authorities = vec!["localhost:9100".into()];
        let status = Arc::new(Mutex::new(json!({})));
        let discovery = Discovery::start(&config, "0.0.0.0:9100".parse().unwrap(), "test", status.clone());
        assert!(discovery.daemon.is_none());
        let status = status.lock().unwrap();
        assert_eq!(status["state"], "error");
        assert!(status["reason"].as_str().unwrap().contains("no served authority"));
    }

    #[test]
    #[ignore = "opens bounded loopback multicast sockets; run explicitly"]
    fn real_responder_can_be_resolved_and_withdrawn() {
        use mdns_sd::ServiceEvent;
        use std::{net::UdpSocket, time::Instant};

        struct Browser(ServiceDaemon);
        impl Drop for Browser {
            fn drop(&mut self) {
                if let Ok(reply) = self.0.shutdown() {
                    reply.recv_timeout(Duration::from_secs(2)).unwrap();
                }
            }
        }

        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        let browser = Browser(ServiceDaemon::new_with_port(port).unwrap());
        browser.0.disable_interface(IfKind::All).unwrap();
        browser.0.enable_interface(IfKind::LoopbackV4).unwrap();
        let events = browser.0.browse(SERVICE_TYPE).unwrap();
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        let mut info = ServiceInfo::new(
            SERVICE_TYPE,
            &format!("Discovery test {suffix}"),
            &format!("test-{suffix}.local."),
            "127.0.0.1",
            9100,
            &[
                ("api", "1"),
                ("protocol", PROTOCOL),
                ("path", "/ms"),
                ("tls", "1"),
                ("authority", "station.local:9100"),
            ][..],
        )
        .unwrap();
        info.set_interfaces(vec![IfKind::LoopbackV4]);
        let fullname = info.get_fullname().to_owned();
        let mut publisher = Discovery {
            daemon: None,
            events: None,
            fullname: None,
            status: Arc::new(Mutex::new(json!({}))),
        };
        publisher
            .activate(
                Advertisement {
                    info,
                    interface: IfKind::LoopbackV4,
                    authority: "station.local:9100".into(),
                },
                port,
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let resolved = loop {
            match events.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap() {
                ServiceEvent::ServiceResolved(info) if info.fullname == fullname => break info,
                _ => {}
            }
        };
        assert_eq!(resolved.port, 9100);
        assert_eq!(resolved.get_property_val_str("protocol"), Some(PROTOCOL));
        assert_eq!(resolved.get_property_val_str("authority"), Some("station.local:9100"));
        assert!(resolved.get_addresses_v4().contains(&std::net::Ipv4Addr::LOCALHOST));
        publisher.stop_daemon();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match events.recv_timeout(deadline.saturating_duration_since(Instant::now())).unwrap() {
                ServiceEvent::ServiceRemoved(_, name) if name == fullname => break,
                _ => {}
            }
        }
    }
}
