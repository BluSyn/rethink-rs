//! rethink-setup: SoftAP Wi-Fi provisioning without the LG app.

use anyhow::{anyhow, bail, Context, Result};
use chrono::Local;
use base64::Engine;
use openssl::ssl::{SslConnector, SslMethod, SslOptions, SslVerifyMode, SslVersion};
use rethink_util::json_splitter;
use rethink_util::mtosp;
use rethink_util::whisen::{self, ExchangeCtx, ExchangeRequest, Step};
use std::env;
use std::io::{Read, Write};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::TlsConnector;

const PUBLIC_KEY: &str = "-----BEGIN PUBLIC KEY-----
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEApYRAZXRWijMuWNr9LHOJ
fcPcZHDYcO3CwRF9olsPvtJpkrDXR7jEDA6qPHF1jvJ7ArxDLVj8rbkwXb3oXNmN
Sc+n0DPNDiRgghDaDyJpN0qfzmt06MKdihVScwghyYKWD+oA9d1+j3wy3W32he+X
7FnS+yUmmbQ8cT0PYS7p2E8YtbgHrH+SbUzHAgBbaS8E92l7f0qOpQFmYEyP/OX+
1n0dLdXXJ8kFxCLP2n8Wy6XXTutrT0YuZCxabPVYSKsjLh86MuHEM6V8BdBoZItW
qA1bDeDvjP7QC93lGxmwIYR0H8VVQq7gBZYWpPfsRSfwsE/PCMrF1WS4sPnSauaV
QwIDAQAB
-----END PUBLIC KEY-----
";

const DEFAULT_OTP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";
const SECONDARY_OTP: &str = "fedcba9876543210fedcba9876543210fedcba9876543210";

/// First cipher for each security mode is used when `--cipher` is omitted.
const CIPHERS_BY_SECURITY: &[(&str, &[&str])] = &[
    ("WPA2_PSK", &["AES", "TKIP", "TKIP_AES"]),
    ("WPA3_SAE", &["AES"]),
    ("WPA_PSK", &["TKIP_AES", "AES", "TKIP"]),
    ("OPEN", &["NONE"]),
    ("WEP", &["WEP"]),
];

#[derive(Debug, PartialEq, Eq)]
struct SetupArgs {
    host: String,
    ssid: String,
    pass: String,
    security: Option<String>,
    cipher: Option<String>,
    thinq2_only: bool,
    help: bool,
}

fn allowed_ciphers(security: &str) -> Option<&'static [&'static str]> {
    CIPHERS_BY_SECURITY
        .iter()
        .find(|(sec, _)| *sec == security)
        .map(|(_, ciphers)| *ciphers)
}

fn parse_setup_args(args: &[String]) -> Result<SetupArgs> {
    if args.is_empty() {
        return Ok(SetupArgs {
            host: String::new(),
            ssid: String::new(),
            pass: String::new(),
            security: None,
            cipher: None,
            thinq2_only: false,
            help: true,
        });
    }
    // Preserve original 3-argument invocation even if SSID or password starts with '-'.
    if args.len() == 3 && !args[0].starts_with('-') {
        return Ok(SetupArgs {
            host: args[0].clone(),
            ssid: args[1].clone(),
            pass: args[2].clone(),
            security: None,
            cipher: None,
            thinq2_only: false,
            help: false,
        });
    }

    let mut security: Option<String> = None;
    let mut cipher: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut i = 0;
    let mut after_double_dash = false;
    while i < args.len() {
        let arg = &args[i];
        if !after_double_dash {
            if arg == "--" {
                after_double_dash = true;
                i += 1;
                continue;
            }
            if arg == "-h" || arg == "--help" {
                return Ok(SetupArgs {
                    host: String::new(),
                    ssid: String::new(),
                    pass: String::new(),
                    security: None,
                    cipher: None,
                    thinq2_only: false,
                    help: true,
                });
            }
            if let Some(val) = arg.strip_prefix("--security=") {
                security = Some(val.to_string());
                i += 1;
                continue;
            }
            if arg == "--security" {
                let Some(val) = args.get(i + 1) else {
                    bail!("--security requires a value");
                };
                security = Some(val.clone());
                i += 2;
                continue;
            }
            if let Some(val) = arg.strip_prefix("--cipher=") {
                cipher = Some(val.to_string());
                i += 1;
                continue;
            }
            if arg == "--cipher" {
                let Some(val) = args.get(i + 1) else {
                    bail!("--cipher requires a value");
                };
                cipher = Some(val.clone());
                i += 2;
                continue;
            }
            if arg.starts_with('-') {
                bail!("Unknown option: {arg}");
            }
        }
        positionals.push(arg.clone());
        i += 1;
    }

    if positionals.len() != 3 {
        bail!("Expected 3 positional arguments: hostname wifi_ssid wifi_password");
    }

    let thinq2_only = security.is_some() || cipher.is_some();
    if thinq2_only {
        let sec = security.unwrap_or_else(|| "WPA2_PSK".into());
        let Some(allowed) = allowed_ciphers(&sec) else {
            let valid: Vec<&str> = CIPHERS_BY_SECURITY.iter().map(|(s, _)| *s).collect();
            bail!("Unsupported --security. Use one of: {}", valid.join(", "));
        };
        let cip = cipher.unwrap_or_else(|| allowed[0].to_string());
        if !allowed.contains(&cip.as_str()) {
            bail!(
                "Unsupported --cipher for {sec}. Use one of: {}",
                allowed.join(", ")
            );
        }
        security = Some(sec);
        cipher = Some(cip);
    }

    Ok(SetupArgs {
        host: positionals[0].clone(),
        ssid: positionals[1].clone(),
        pass: positionals[2].clone(),
        security,
        cipher,
        thinq2_only,
        help: false,
    })
}

/// Dual-profile WashTowers (e.g. WKEX200HWA) expect two distinct OTPs in `setCertInfo`.
fn cert_otp(device_info: &serde_json::Value) -> serde_json::Value {
    if device_info
        .get("arrayData")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| arr.len() == 2)
    {
        serde_json::json!([DEFAULT_OTP, SECONDARY_OTP])
    } else {
        serde_json::json!(DEFAULT_OTP)
    }
}

fn usage() {
    eprintln!(
        "Usage:
\trethink-setup [--security <mode>] [--cipher <cipher>] hostname wifi_ssid wifi_password

\thostname is usually 192.168.120.254, or 192.168.1.1 for appliances whose SoftAP hands out 192.168.1.x addresses
\t--security  ThinQ2 Wi-Fi mode: WPA2_PSK (default), WPA3_SAE, WPA_PSK, OPEN, or WEP
\t--cipher    ThinQ2 cipher: AES (default for WPA2_PSK and WPA3_SAE), TKIP, TKIP_AES, NONE, or WEP
\tWith either option, only the ThinQ2 protocol is used. For OPEN, pass an empty password.

\tAlways quote the password (special chars like ! $ etc.):
\t  rethink-setup 192.168.120.254 'MySSID' 'MyPassword!'

\tOptional env (for modules that accept setApInfo but never join STA):
\t  SETUP_SECURITY=WPA2_PSK|WPA_PSK   (default WPA2_PSK)
\t  SETUP_FORMAT=B64|plain           (default B64)
\t  SETUP_CIPHER=AES                 (default AES)
\t  SETUP_RELEASE_DELAY_MS=3000      (delay before releaseDev)
\t  SETUP_FREQ=2417                  (force AP frequency MHz; else taken from scan)
\t  SETUP_AP_BSSID=aa:bb:cc:dd:ee:ff (home AP MAC if known — not the SoftAP IP)
\t  SETUP_SSID_AS_BSSID=1            (also send B64 SSID in legacy \"bssid\" field; default on)

\tThinQ1 (port 5500) then ThinQ2 are tried together, in parallel with Whisen HTTP-over-TLS on port 9000.
\tThe first protocol to succeed wins.
"
    );
}

fn b64(s: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
}

async fn connect_tls(host: &str, port: u16) -> Result<tokio_rustls::client::TlsStream<TcpStream>> {
    // SoftAP uses a self-signed device cert — disable verification via custom verifier.
    let config = ClientConfig::builder()
        .dangerous()
        .with_custom_certificate_verifier(std::sync::Arc::new(NoVerifier))
        .with_no_client_auth();
    let connector = TlsConnector::from(std::sync::Arc::new(config));
    let tcp = TcpStream::connect((host, port))
        .await
        .with_context(|| format!("connect {host}:{port}"))?;
    let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
        .unwrap_or_else(|_| rustls::pki_types::ServerName::try_from("localhost").unwrap());
    let tls = connector.connect(server_name, tcp).await?;
    Ok(tls)
}

#[derive(Debug)]
struct NoVerifier;

impl rustls::client::danger::ServerCertVerifier for NoVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        rustls::crypto::ring::default_provider()
            .signature_verification_algorithms
            .supported_schemes()
    }
}

async fn thinq1_request(host: &str, xml: &str) -> Result<String> {
    let mut stream = connect_tls(host, 5500).await?;
    let frame = mtosp::format(xml);
    stream.write_all(&frame).await?;

    let mut splitter = mtosp::Splitter::new();
    let mut buf = [0u8; 4096];
    let result = timeout(Duration::from_secs(30), async {
        loop {
            let n = stream.read(&mut buf).await?;
            if n == 0 {
                bail!("connection closed");
            }
            for &byte in &buf[..n] {
                if let Some(xml) = splitter.feed(byte)? {
                    return Ok::<String, anyhow::Error>(xml);
                }
            }
        }
    })
    .await??;
    Ok(result)
}

async fn thinq1_setup(host: &str, ssid: &str, pass: &str) -> Result<()> {
    println!("Connecting to {host}:5500");
    println!("Request: deviceinfo");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let resp = thinq1_request(
        host,
        &format!(
            r#"<mTosp><data type="deviceinfo"><time>{now}</time><reg>000</reg><errorCode>N</errorCode></data></mTosp>"#
        ),
    )
    .await?;
    println!("response: {resp}");

    let b64ssid = b64(ssid);
    let b64password = b64(pass);
    println!("Request: apinfo");
    let resp = thinq1_request(
        host,
        &format!(
            r#"<mTosp><data type="apinfo">
		<format>B64</format>
		<bssid>{b64ssid}</bssid>
		<security>WPA_PSK</security>
		<password>{b64password}</password>
		<subCountryCode>DE</subCountryCode>
		<regionalCode>rethink</regionalCode>
	</data></mTosp>"#
        ),
    )
    .await?;
    println!("response: {resp}");
    println!("ThinQ1 setup successful, see rethink-cloud logs for a follow-up");
    Ok(())
}

async fn thinq2_setup(
    host: &str,
    ssid: &str,
    pass: &str,
    cli_security: Option<&str>,
    cli_cipher: Option<&str>,
) -> Result<()> {
    let explicit_wifi_opts = cli_security.is_some() || cli_cipher.is_some();
    let security = cli_security
        .map(str::to_string)
        .or_else(|| env::var("SETUP_SECURITY").ok())
        .unwrap_or_else(|| "WPA2_PSK".into());
    let cipher = cli_cipher
        .map(str::to_string)
        .or_else(|| env::var("SETUP_CIPHER").ok())
        .unwrap_or_else(|| "AES".into());
    let format = env::var("SETUP_FORMAT")
        .unwrap_or_else(|_| "B64".into())
        .to_uppercase();
    let release_delay_ms: u64 = env::var("SETUP_RELEASE_DELAY_MS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(3000);
    let force_freq = env::var("SETUP_FREQ").ok();
    let ap_bssid = env::var("SETUP_AP_BSSID").ok();
    let ssid_as_bssid = env::var("SETUP_SSID_AS_BSSID")
        .map(|v| v != "0")
        .unwrap_or(true);

    println!(
        "Wi-Fi credentials: ssid_len={} pass_len={} security={security} cipher={cipher} format={format}",
        ssid.len(),
        pass.len()
    );
    println!("Connecting to {host}:5500");
    let mut stream = connect_tls(host, 5500).await?;
    println!("TLS connection established");

    async fn write_json(
        stream: &mut tokio_rustls::client::TlsStream<TcpStream>,
        obj: &serde_json::Value,
    ) -> Result<()> {
        let mut line = serde_json::to_string(obj)?;
        line.push('\n');
        stream.write_all(line.as_bytes()).await?;
        Ok(())
    }

    fn build_ap_info(
        ssid: &str,
        pass: &str,
        format: &str,
        security: &str,
        cipher: &str,
        force_freq: &Option<String>,
        ap_bssid: &Option<String>,
        ssid_as_bssid: bool,
        extra: serde_json::Map<String, serde_json::Value>,
    ) -> serde_json::Value {
        let use_b64 = format == "B64";
        let ssid_v = if use_b64 { b64(ssid) } else { ssid.to_string() };
        let pass_v = if use_b64 { b64(pass) } else { pass.to_string() };
        let mut data = serde_json::Map::new();
        data.insert(
            "format".into(),
            serde_json::json!(if use_b64 { "B64" } else { "plain" }),
        );
        data.insert("ssid".into(), serde_json::json!(ssid_v.clone()));
        data.insert("password".into(), serde_json::json!(pass_v));
        data.insert("security".into(), serde_json::json!(security));
        data.insert("cipher".into(), serde_json::json!(cipher));
        data.insert("subCountryCode".into(), serde_json::json!("DE"));
        data.insert("regionalCode".into(), serde_json::json!("eic"));
        data.insert("constantConnect".into(), serde_json::json!("Y"));
        data.insert("multiProfile".into(), serde_json::json!("Y"));
        if let Some(b) = ap_bssid {
            data.insert("bssid".into(), serde_json::json!(b));
        } else if ssid_as_bssid {
            data.insert("bssid".into(), serde_json::json!(ssid_v));
        }
        if let Some(f) = force_freq {
            if let Ok(n) = f.parse::<i64>() {
                data.insert("frequency".into(), serde_json::json!(n));
            } else {
                data.insert("frequency".into(), serde_json::json!(f));
            }
        }
        for (k, v) in extra {
            data.insert(k, v);
        }
        serde_json::Value::Object(data)
    }

    write_json(
        &mut stream,
        &serde_json::json!({
            "type": "request",
            "cmd": "setDeviceInit",
            "data": { "set": "true", "constantConnect": "Y" }
        }),
    )
    .await?;

    let mut splitter = json_splitter::Splitter::new();
    let mut buf = [0u8; 8192];
    let mut ap_info_pass = 0u32;
    let mut done = false;

    while !done {
        // Some modules stop answering partway (e.g. no reply to setCertInfo on a split WashTower).
        let n = timeout(Duration::from_secs(30), stream.read(&mut buf))
            .await
            .map_err(|_| anyhow!("ThinQ2 setup timed out waiting for a reply"))??;
        if n == 0 {
            bail!("connection closed");
        }
        for &byte in &buf[..n] {
            if let Some(json) = splitter.feed(byte)? {
                println!("{json}");
                if json.get("type").and_then(|t| t.as_str()) != Some("response") {
                    continue;
                }
                if let Some(result) = json.pointer("/data/result").and_then(|r| r.as_str()) {
                    if result != "000" {
                        eprintln!("Error code returned!");
                        continue;
                    }
                }
                let cmd = json.get("cmd").and_then(|c| c.as_str()).unwrap_or("");
                match cmd {
                    "setDeviceInit" => {
                        write_json(
                            &mut stream,
                            &serde_json::json!({
                                "type": "request",
                                "cmd": "getDeviceInfo",
                                "data": {
                                    "subCountryCode": "DE",
                                    "regionalCode": "eic",
                                    "timezone": "+0100",
                                    "publicKey": PUBLIC_KEY,
                                    "constantConnect": "Y",
                                }
                            }),
                        )
                        .await?;
                    }
                    "getDeviceInfo" => {
                        let info = json.get("data").cloned().unwrap_or(serde_json::json!({}));
                        println!(
                            "Device: model={} type={} protocol={} modem={} multiProfile={} wpa3={}",
                            info.get("modelName").and_then(|v| v.as_str()).unwrap_or("?"),
                            info.get("deviceType").and_then(|v| v.as_str()).unwrap_or("?"),
                            info.get("protocolVer").and_then(|v| v.as_str()).unwrap_or("?"),
                            info.get("demandType")
                                .or_else(|| info.get("modemType"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("?"),
                            info.get("supportsMultiProfile")
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "?".into()),
                            info.get("supportsWpa3")
                                .map(|v| v.to_string())
                                .unwrap_or_else(|| "?".into()),
                        );
                        write_json(
                            &mut stream,
                            &serde_json::json!({
                                "type": "request",
                                "cmd": "setCertInfo",
                                "data": {
                                    "otp": cert_otp(&info),
                                    "svccode": "SVC202",
                                    "svcphase": "OP",
                                    "constantConnect": "Y",
                                }
                            }),
                        )
                        .await?;
                    }
                    "setCertInfo" => {
                        ap_info_pass = 1;
                        let data = build_ap_info(
                            ssid,
                            pass,
                            &format,
                            &security,
                            &cipher,
                            &force_freq,
                            &ap_bssid,
                            ssid_as_bssid,
                            serde_json::Map::new(),
                        );
                        let keys: Vec<_> = data
                            .as_object()
                            .map(|o| {
                                o.keys()
                                    .filter(|k| k.as_str() != "password")
                                    .cloned()
                                    .collect()
                            })
                            .unwrap_or_default();
                        println!("setApInfo pass {ap_info_pass}: keys={}", keys.join(","));
                        write_json(
                            &mut stream,
                            &serde_json::json!({
                                "type": "request",
                                "cmd": "setApInfo",
                                "data": data,
                            }),
                        )
                        .await?;
                    }
                    "setApInfo" => {
                        let hn = json.pointer("/data/homeNetwork");
                        if ap_info_pass == 1 && hn.is_some() && force_freq.is_none() && !explicit_wifi_opts {
                            ap_info_pass = 2;
                            let mut extra = serde_json::Map::new();
                            if let Some(freq) = hn.and_then(|h| h.get("freq")) {
                                extra.insert("frequency".into(), freq.clone());
                            }
                            if let Some(sec) = hn.and_then(|h| h.get("security")) {
                                extra.insert("security".into(), sec.clone());
                            }
                            if let Some(enc) = hn.and_then(|h| h.get("encryption")) {
                                extra.insert("cipher".into(), enc.clone());
                            }
                            println!(
                                "setApInfo pass 2 (scan refine): freq={:?} security={:?} encryption={:?} oui={:?}",
                                hn.and_then(|h| h.get("freq")),
                                hn.and_then(|h| h.get("security")),
                                hn.and_then(|h| h.get("encryption")),
                                hn.and_then(|h| h.get("oui")),
                            );
                            let data = build_ap_info(
                                ssid,
                                pass,
                                &format,
                                &security,
                                &cipher,
                                &force_freq,
                                &ap_bssid,
                                ssid_as_bssid,
                                extra,
                            );
                            write_json(
                                &mut stream,
                                &serde_json::json!({
                                    "type": "request",
                                    "cmd": "setApInfo",
                                    "data": data,
                                }),
                            )
                            .await?;
                        } else {
                            println!(
                                "setApInfo ok (pass {ap_info_pass}); waiting {release_delay_ms}ms before releaseDev"
                            );
                            tokio::time::sleep(Duration::from_millis(release_delay_ms)).await;
                            write_json(
                                &mut stream,
                                &serde_json::json!({
                                    "type": "request",
                                    "cmd": "releaseDev",
                                    "data": { "constantConnect": "Y" }
                                }),
                            )
                            .await?;
                        }
                    }
                    "releaseDev" => {
                        println!("Setup completed, the device will now connect to your Wi-Fi");
                        tokio::time::sleep(Duration::from_millis(1500)).await;
                        println!("ThinQ2 setup successful, see rethink-cloud logs for a follow-up");
                        done = true;
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

/// TLS 1.2 only, legacy ciphers, no certificate check. The QCA4002 module needs that profile.
fn whisen_connector() -> Result<SslConnector> {
    let mut builder = SslConnector::builder(SslMethod::tls_client())?;
    builder.set_verify(SslVerifyMode::NONE);
    builder.set_min_proto_version(Some(SslVersion::TLS1_2))?;
    builder.set_max_proto_version(Some(SslVersion::TLS1_2))?;
    builder.set_cipher_list("ALL:@SECLEVEL=0")?;
    // SSL_OP_ALL includes SSL_OP_LEGACY_SERVER_CONNECT. Unsafe renegotiation is not in that mask.
    builder.set_options(SslOptions::ALL | SslOptions::ALLOW_UNSAFE_LEGACY_RENEGOTIATION);
    Ok(builder.build())
}

fn whisen_exchange(host: &str, req: &ExchangeRequest) -> Result<String> {
    let payload = whisen::encode_exchange_request(req);
    println!("Request: POST {}", req.path);
    let connector = whisen_connector()?;
    let tcp = std::net::TcpStream::connect((host, whisen::WHISEN_PORT))
        .with_context(|| format!("connect {host}:{}", whisen::WHISEN_PORT))?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(15)))?;
    let mut stream = connector.connect(host, tcp)?;
    stream.write_all(payload.as_bytes())?;
    let mut buf = Vec::new();
    // The module closes after the reply. A close mid-read is the end of the response.
    if let Err(e) = stream.read_to_end(&mut buf) {
        if buf.is_empty() {
            return Err(e.into());
        }
    }
    let reply = String::from_utf8_lossy(&buf).into_owned();
    println!(
        "response: {}",
        serde_json::to_string(&reply).unwrap_or_default()
    );
    Ok(reply)
}

fn whisen_setup_blocking(host: &str, ssid: &str, pass: &str) -> Result<()> {
    println!("Connecting to {host}:{}", whisen::WHISEN_PORT);
    let minutes = Local::now().offset().local_minus_utc() / 60;
    let tz = whisen::timezone(minutes);
    let ctx = ExchangeCtx {
        nation: "DE",
        regional_code: "rethink",
        ssid,
        password: pass,
        tz: &tz,
    };
    let mut step = Step::Start;
    let mut last_reply: Option<String> = None;
    loop {
        if step == Step::AfterInfo {
            if let Some(info) = last_reply.as_deref().and_then(whisen::parse_members) {
                println!("device info: {info:?}");
            }
        }
        let (next, req) =
            whisen::advance(step, last_reply.as_deref(), &ctx).map_err(|e| anyhow!(e))?;
        let Some(req) = req else {
            break;
        };
        let reply = whisen_exchange(host, &req)?;
        step = next;
        last_reply = Some(reply);
    }
    println!("Whisen setup successful, see rethink-cloud logs for a follow-up");
    Ok(())
}

/// ThinQ1 first, then ThinQ2. An appliance speaks only one of them.
async fn thinq_setup(host: &str, ssid: &str, pass: &str) -> Result<()> {
    println!("Trying ThinQ 1 setup");
    match thinq1_setup(host, ssid, pass).await {
        Ok(()) => Ok(()),
        Err(e) => {
            println!("ThinQ 1 setup failed {e}");
            println!("Trying ThinQ 2 setup");
            thinq2_setup(host, ssid, pass, None, None).await
        }
    }
}

/// First success wins. A failure does not cancel the attempt that is still running.
async fn run_setups(host: &str, ssid: &str, pass: &str) -> Result<()> {
    let host_w = host.to_string();
    let ssid_w = ssid.to_string();
    let pass_w = pass.to_string();
    let whisen_task = tokio::spawn(async move {
        tokio::task::spawn_blocking(move || whisen_setup_blocking(&host_w, &ssid_w, &pass_w))
            .await
            .map_err(|e| anyhow!("whisen task: {e}"))?
    });

    let host_t = host.to_string();
    let ssid_t = ssid.to_string();
    let pass_t = pass.to_string();
    let thinq_task = tokio::spawn(async move { thinq_setup(&host_t, &ssid_t, &pass_t).await });

    tokio::pin!(whisen_task);
    tokio::pin!(thinq_task);
    tokio::select! {
        w = &mut whisen_task => match w {
            Ok(Ok(())) => {
                thinq_task.abort();
                Ok(())
            }
            Ok(Err(e)) => {
                println!("Whisen setup failed {e}");
                match thinq_task.await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e2)) => bail!("Setup failed: whisen: {e}; thinq: {e2}"),
                    Err(e2) => bail!("Setup failed: whisen: {e}; thinq task: {e2}"),
                }
            }
            Err(e) => bail!("whisen task: {e}"),
        },
        t = &mut thinq_task => match t {
            Ok(Ok(())) => {
                whisen_task.abort();
                Ok(())
            }
            Ok(Err(e)) => {
                println!("ThinQ setup failed {e}");
                match whisen_task.await {
                    Ok(Ok(())) => Ok(()),
                    Ok(Err(e2)) => bail!("Setup failed: thinq: {e}; whisen: {e2}"),
                    Err(e2) => bail!("Setup failed: thinq: {e}; whisen task: {e2}"),
                }
            }
            Err(e) => bail!("thinq task: {e}"),
        },
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let parsed = match parse_setup_args(&raw_args) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("{e}");
            usage();
            std::process::exit(1);
        }
    };
    if parsed.help {
        usage();
        return Ok(());
    }

    let result = if parsed.thinq2_only {
        thinq2_setup(
            &parsed.host,
            &parsed.ssid,
            &parsed.pass,
            parsed.security.as_deref(),
            parsed.cipher.as_deref(),
        )
        .await
    } else {
        run_setups(&parsed.host, &parsed.ssid, &parsed.pass).await
    };

    match result {
        Ok(()) => {
            print_footer();
            Ok(())
        }
        Err(e) => {
            println!("Setup failed {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vec_s(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn whisen_connector_uses_port_9000() {
        assert_eq!(rethink_util::whisen::WHISEN_PORT, 9000);
        let connector = whisen_connector().expect("legacy TLS profile builds");
        let _ = connector;
    }

    #[test]
    fn three_arg_invocation_allows_dash_prefixed_ssid_or_password() {
        let p = parse_setup_args(&vec_s(&["192.168.120.254", "-my-ssid", "--pass!"])).unwrap();
        assert_eq!(p.host, "192.168.120.254");
        assert_eq!(p.ssid, "-my-ssid");
        assert_eq!(p.pass, "--pass!");
        assert!(!p.thinq2_only);
        assert!(p.security.is_none());
        assert!(p.cipher.is_none());
    }

    #[test]
    fn security_and_cipher_flags_validate_and_enable_thinq2_only() {
        let p = parse_setup_args(&vec_s(&[
            "--security",
            "WPA3_SAE",
            "192.168.120.254",
            "MyWifi",
            "secret",
        ]))
        .unwrap();
        assert!(p.thinq2_only);
        assert_eq!(p.security.as_deref(), Some("WPA3_SAE"));
        assert_eq!(p.cipher.as_deref(), Some("AES"));

        let open = parse_setup_args(&vec_s(&[
            "--security=OPEN",
            "192.168.120.254",
            "Guest",
            "",
        ]))
        .unwrap();
        assert_eq!(open.cipher.as_deref(), Some("NONE"));

        assert!(parse_setup_args(&vec_s(&[
            "--security",
            "WPA3_SAE",
            "--cipher",
            "TKIP",
            "192.168.120.254",
            "MyWifi",
            "secret",
        ]))
        .is_err());

        assert!(parse_setup_args(&vec_s(&[
            "--security",
            "BOGUS",
            "192.168.120.254",
            "MyWifi",
            "secret",
        ]))
        .is_err());
    }

    #[test]
    fn dual_profile_washtower_uses_two_distinct_otps() {
        let single = serde_json::json!({ "modelName": "RAC_056905_WW" });
        assert_eq!(cert_otp(&single), serde_json::json!(DEFAULT_OTP));

        let dual = serde_json::json!({
            "arrayData": [{ "deviceType": "201" }, { "deviceType": "202" }]
        });
        assert_eq!(
            cert_otp(&dual),
            serde_json::json!([DEFAULT_OTP, SECONDARY_OTP])
        );
    }
}

fn print_footer() {
    println!(
        "

    Author's request: 

    Once you finish setting up rethink (or encounter a problem), please let
    me know about your experiences by filling out this form:
    		https://forms.gle/B4vUGGZHa8HsfsQW6 
    Thanks!
"
    );
}
