//! Real Home Assistant MQTT client via rumqttc, wired to HaMqttSink.

use anyhow::{bail, Context, Result};
use rethink_core::config::HaConfig;
use rethink_core::ha::HaMqttSink;
use rumqttc::{
    AsyncClient, Event, Incoming, LastWill, MqttOptions, QoS, TlsConfiguration, Transport,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use url::Url;

#[derive(Debug, Default, PartialEq, Eq)]
struct BrokerTlsFiles {
    ca: Option<Vec<u8>>,
    client_auth: Option<(Vec<u8>, Vec<u8>)>,
}

fn non_empty(path: Option<&str>) -> Option<&str> {
    path.filter(|p| !p.is_empty())
}

/// Read optional broker CA and client cert/key files once at startup.
fn load_broker_tls_files(cfg: &HaConfig) -> Result<BrokerTlsFiles> {
    let ca_path = non_empty(cfg.mqtt_ca_file.as_deref());
    let cert_path = non_empty(cfg.mqtt_cert_file.as_deref());
    let key_path = non_empty(cfg.mqtt_key_file.as_deref());

    if cert_path.is_some() != key_path.is_some() {
        bail!("mqtt_cert_file and mqtt_key_file must be set together");
    }

    let ca = match ca_path {
        Some(p) => Some(std::fs::read(p).with_context(|| format!("read mqtt_ca_file {p}"))?),
        None => None,
    };
    let client_auth = match (cert_path, key_path) {
        (Some(cert), Some(key)) => Some((
            std::fs::read(cert).with_context(|| format!("read mqtt_cert_file {cert}"))?,
            std::fs::read(key).with_context(|| format!("read mqtt_key_file {key}"))?,
        )),
        _ => None,
    };
    Ok(BrokerTlsFiles { ca, client_auth })
}

fn build_tls_transport(files: &BrokerTlsFiles) -> Result<Transport> {
    if files.ca.is_none() && files.client_auth.is_none() {
        return Ok(Transport::tls_with_default_config());
    }

    let mut roots = rustls::RootCertStore::empty();
    if let Some(ca_pem) = files.ca.as_deref() {
        let certs: Vec<_> = CertificateDer::pem_slice_iter(ca_pem)
            .collect::<std::result::Result<_, _>>()
            .context("parse PEM certificates from mqtt_ca_file")?;
        let (added, _) = roots.add_parsable_certificates(certs);
        if added == 0 {
            bail!("no valid CA certificate found in mqtt_ca_file");
        }
    } else {
        let native = rustls_native_certs::load_native_certs();
        let (added, _) = roots.add_parsable_certificates(native.certs);
        if added == 0 {
            bail!("could not load platform root certificates");
        }
    }

    let builder = rustls::ClientConfig::builder().with_root_certificates(roots);
    let tls_config = match files.client_auth.as_ref() {
        Some((cert_pem, key_pem)) => {
            let certs: Vec<_> = CertificateDer::pem_slice_iter(cert_pem)
                .collect::<std::result::Result<_, _>>()
                .context("parse PEM certificates from mqtt_cert_file")?;
            if certs.is_empty() {
                bail!("no valid certificate found in mqtt_cert_file");
            }
            let key = PrivateKeyDer::from_pem_slice(key_pem)
                .context("parse PEM private key from mqtt_key_file")?;
            builder
                .with_client_auth_cert(certs, key)
                .context("configure MQTT client certificate")?
        }
        None => builder.with_no_client_auth(),
    };

    Ok(Transport::tls_with_config(TlsConfiguration::Rustls(
        Arc::new(tls_config),
    )))
}

pub async fn start_ha_client(sink: Arc<HaMqttSink>) -> Result<()> {
    let cfg = sink.config.clone();
    let (host, port, use_tls) = parse_mqtt_url(&cfg.mqtt_url)?;
    let tls_files = load_broker_tls_files(&cfg)?;
    let mut opts = MqttOptions::new("rethink-cloud", host, port);
    opts.set_keep_alive(Duration::from_secs(30));
    if !cfg.mqtt_user.is_empty() {
        opts.set_credentials(&cfg.mqtt_user, &cfg.mqtt_pass);
    }
    let will = LastWill::new(
        format!("{}/availability", cfg.rethink_prefix),
        b"offline".to_vec(),
        QoS::AtLeastOnce,
        true,
    );
    opts.set_last_will(will);
    if use_tls {
        opts.set_transport(build_tls_transport(&tls_files)?);
    }

    let (client, mut eventloop) = AsyncClient::new(opts, 64);

    // Single ordered publisher task: preserves retain order for discovery bursts
    // and surfaces publish errors instead of fire-and-forget spawns.
    let (pub_tx, mut pub_rx) = mpsc::unbounded_channel::<(String, Vec<u8>, bool)>();
    let client_pub = client.clone();
    tokio::spawn(async move {
        while let Some((topic, payload, retain)) = pub_rx.recv().await {
            if let Err(e) = client_pub
                .publish(&topic, QoS::AtLeastOnce, retain, payload)
                .await
            {
                tracing::warn!(
                    target: "rethink_ha",
                    %topic,
                    error = %e,
                    "HA MQTT publish failed"
                );
            }
        }
    });

    sink.set_publish_fn(move |topic, payload, retain| {
        if pub_tx.send((topic, payload, retain)).is_err() {
            tracing::warn!(
                target: "rethink_ha",
                "HA MQTT publisher channel closed; dropping publish"
            );
        }
    });

    let prefix = cfg.rethink_prefix.clone();
    let discovery = cfg.discovery_prefix.clone();
    let sink2 = sink.clone();

    tokio::spawn(async move {
        loop {
            match eventloop.poll().await {
                Ok(Event::Incoming(Incoming::ConnAck(_))) => {
                    *sink2.connected.lock() = true;
                    rethink_core::logging::log("status", &["HA mqtt connection established"]);
                    sink2.published_availability.lock().clear();
                    let _ = client
                        .subscribe(format!("{discovery}/status"), QoS::AtLeastOnce)
                        .await;
                    let _ = client
                        .subscribe(format!("{prefix}/+/+/set"), QoS::AtLeastOnce)
                        .await;
                    let _ = client
                        .subscribe(format!("{prefix}/+/+/+/set"), QoS::AtLeastOnce)
                        .await;
                    let _ = client
                        .subscribe(format!("{prefix}/+/availability"), QoS::AtLeastOnce)
                        .await;
                    let _ = client
                        .publish(
                            format!("{prefix}/availability"),
                            QoS::AtLeastOnce,
                            true,
                            b"online".to_vec(),
                        )
                        .await;
                    sink2.emit_discovery();
                }
                Ok(Event::Incoming(Incoming::Publish(p))) => {
                    sink2.handle_message(&p.topic, &p.payload, p.retain);
                }
                Ok(Event::Incoming(Incoming::Disconnect)) => {
                    *sink2.connected.lock() = false;
                    rethink_core::logging::log("status", &["HA mqtt connection lost"]);
                }
                Ok(_) => {}
                Err(e) => {
                    *sink2.connected.lock() = false;
                    rethink_core::logging::log("status", &[&format!("HA mqtt error: {e}")]);
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        }
    });

    Ok(())
}

fn parse_mqtt_url(url: &str) -> Result<(String, u16, bool)> {
    let u = Url::parse(url).with_context(|| format!("parse mqtt_url {url}"))?;
    let host = u.host_str().unwrap_or("127.0.0.1").to_string();
    let use_tls = u.scheme() == "mqtts" || u.scheme() == "ssl";
    let port = u.port().unwrap_or(if use_tls { 8883 } else { 1883 });
    Ok((host, port, use_tls))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mqtt_plain() {
        let (host, port, tls) = parse_mqtt_url("mqtt://ha.local:1883").unwrap();
        assert_eq!(host, "ha.local");
        assert_eq!(port, 1883);
        assert!(!tls);
    }

    #[test]
    fn parse_mqtts_defaults_port_and_tls() {
        let (host, port, tls) = parse_mqtt_url("mqtts://broker.example").unwrap();
        assert_eq!(host, "broker.example");
        assert_eq!(port, 8883);
        assert!(tls);
    }

    #[test]
    fn parse_ssl_scheme() {
        let (_, port, tls) = parse_mqtt_url("ssl://10.0.0.1:8884").unwrap();
        assert_eq!(port, 8884);
        assert!(tls);
    }

    fn base_ha_cfg() -> HaConfig {
        HaConfig {
            mqtt_url: "mqtts://10.0.0.5:8883".into(),
            discovery_prefix: "homeassistant".into(),
            rethink_prefix: "rethink".into(),
            mqtt_user: String::new(),
            mqtt_pass: String::new(),
            mqtt_ca_file: None,
            mqtt_cert_file: None,
            mqtt_key_file: None,
        }
    }

    fn temp_dir(label: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rethink-mqtt-tls-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn broker_tls_nothing_configured_returns_empty() {
        let files = load_broker_tls_files(&base_ha_cfg()).unwrap();
        assert_eq!(files, BrokerTlsFiles::default());
    }

    #[test]
    fn broker_tls_ca_alone_is_loaded() {
        let dir = temp_dir("ca");
        let ca_path = dir.join("ca.crt");
        std::fs::write(&ca_path, b"CA").unwrap();
        let mut cfg = base_ha_cfg();
        cfg.mqtt_ca_file = Some(ca_path.to_string_lossy().into());
        let files = load_broker_tls_files(&cfg).unwrap();
        assert_eq!(files.ca.as_deref(), Some(b"CA".as_slice()));
        assert!(files.client_auth.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broker_tls_ca_and_client_cert_key_are_loaded() {
        let dir = temp_dir("mtls");
        let ca_path = dir.join("ca.crt");
        let cert_path = dir.join("client.crt");
        let key_path = dir.join("client.key");
        std::fs::write(&ca_path, b"CA").unwrap();
        std::fs::write(&cert_path, b"CERT").unwrap();
        std::fs::write(&key_path, b"KEY").unwrap();
        let mut cfg = base_ha_cfg();
        cfg.mqtt_ca_file = Some(ca_path.to_string_lossy().into());
        cfg.mqtt_cert_file = Some(cert_path.to_string_lossy().into());
        cfg.mqtt_key_file = Some(key_path.to_string_lossy().into());
        let files = load_broker_tls_files(&cfg).unwrap();
        assert_eq!(files.ca.as_deref(), Some(b"CA".as_slice()));
        assert_eq!(
            files.client_auth,
            Some((b"CERT".to_vec(), b"KEY".to_vec()))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broker_tls_refuses_cert_or_key_alone() {
        let dir = temp_dir("half");
        let cert_path = dir.join("only.crt");
        let key_path = dir.join("only.key");
        std::fs::write(&cert_path, b"CERT").unwrap();
        std::fs::write(&key_path, b"KEY").unwrap();

        let mut only_cert = base_ha_cfg();
        only_cert.mqtt_cert_file = Some(cert_path.to_string_lossy().into());
        let err = load_broker_tls_files(&only_cert).unwrap_err();
        assert!(err.to_string().contains("set together"), "{err}");

        let mut only_key = base_ha_cfg();
        only_key.mqtt_key_file = Some(key_path.to_string_lossy().into());
        let err = load_broker_tls_files(&only_key).unwrap_err();
        assert!(err.to_string().contains("set together"), "{err}");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broker_tls_transport_builds_from_real_pem_files() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let dir = temp_dir("pem");
        let ca_key = dir.join("ca.key");
        let ca_cert = dir.join("ca.crt");
        let ca = crate::certs::load_or_create(&ca_key, &ca_cert).unwrap();

        // CA alone
        let mut cfg = base_ha_cfg();
        cfg.mqtt_ca_file = Some(ca_cert.to_string_lossy().into());
        let files = load_broker_tls_files(&cfg).unwrap();
        assert!(matches!(
            build_tls_transport(&files).unwrap(),
            Transport::Tls(TlsConfiguration::Rustls(_))
        ));

        // CA + client cert/key
        cfg.mqtt_cert_file = Some(ca_cert.to_string_lossy().into());
        cfg.mqtt_key_file = Some(ca_key.to_string_lossy().into());
        let files = load_broker_tls_files(&cfg).unwrap();
        assert!(matches!(
            build_tls_transport(&files).unwrap(),
            Transport::Tls(TlsConfiguration::Rustls(_))
        ));

        // Client cert/key with platform roots (no custom CA)
        cfg.mqtt_ca_file = None;
        let files = load_broker_tls_files(&cfg).unwrap();
        assert!(matches!(
            build_tls_transport(&files).unwrap(),
            Transport::Tls(TlsConfiguration::Rustls(_))
        ));

        // Invalid CA PEM is rejected
        let bad_files = BrokerTlsFiles {
            ca: Some(b"not a cert".to_vec()),
            client_auth: None,
        };
        assert!(build_tls_transport(&bad_files).is_err());

        let _ = ca;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
