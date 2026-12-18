use std::net::ToSocketAddrs;
use std::sync::{
    atomic::{AtomicU8, Ordering::Relaxed},
    Arc,
};
use std::time::Duration;
use ureq::{rustls, ReadWrite, TlsConnector};

struct Handshake {
    stage: Arc<AtomicU8>,
    config: Arc<rustls::ClientConfig>,
}

impl TlsConnector for Handshake {
    fn connect(
        &self,
        name: &str,
        io: Box<dyn ReadWrite>,
    ) -> Result<Box<dyn ReadWrite>, ureq::Error> {
        self.stage.store(2, Relaxed);
        let stream = self.config.connect(name, io)?;
        self.stage.store(3, Relaxed);
        Ok(stream)
    }
}

pub(super) fn check(host: &str) -> String {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // Match ureq 2's ring provider and WebPKI trust store.
    #[allow(deprecated)]
    let config = rustls::ClientConfig::builder_with_provider(
        rustls::crypto::ring::default_provider().into(),
    )
    .with_safe_default_protocol_versions()
    .expect("ring supports TLS 1.2 and 1.3")
    .with_root_certificates(roots)
    .with_no_client_auth();
    let stage = Arc::new(AtomicU8::new(0));
    let dns = stage.clone();
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .try_proxy_from_env(false)
        .timeout(Duration::from_secs(4))
        .resolver(move |addr: &str| {
            let answers: Vec<_> = addr.to_socket_addrs()?.collect();
            if !answers.is_empty() {
                dns.store(1, Relaxed);
            }
            Ok(answers)
        })
        .tls_connector(Arc::new(Handshake {
            stage: stage.clone(),
            config: Arc::new(config),
        }))
        .build();
    match agent.head(&format!("https://{host}")).call() {
        Ok(response) => format!("[OK] {host}: DNS, TCP, TLS → HTTP {}", response.status()),
        Err(ureq::Error::Status(code, _)) => format!("[WARN] {host}: DNS, TCP, TLS → HTTP {code}"),
        Err(ureq::Error::Transport(t)) => {
            let step = ["DNS", "TCP", "TLS", "HTTP"][stage.load(Relaxed) as usize];
            format!(
                "[WARN] {host}: сбой на этапе {step} ({})",
                crate::config::transport_reason(&t)
            )
        }
    }
}

#[test]
fn separates_refusal_and_tls_eof() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let server = std::thread::spawn(move || drop(listener.accept().unwrap()));
    assert!(check(&address).contains("этапе TLS"));
    server.join().unwrap();
    assert!(check(&address).contains("этапе TCP"));
}

// UDP connect performs a route lookup without sending any application data.
pub(super) fn source_available(destination: std::net::SocketAddrV4) -> bool {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|socket| {
            socket.connect(destination)?;
            socket.local_addr()
        })
        .is_ok_and(|addr| !addr.ip().is_unspecified())
}

#[test]
fn loopback_has_a_source_address() {
    assert!(source_available(std::net::SocketAddrV4::new(
        std::net::Ipv4Addr::LOCALHOST,
        53
    )));
}
