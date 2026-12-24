use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Proxy, ProxyProtocol};

use super::*;

#[test]
fn verifies_certificates_with_the_system() {
    let client = ReleaseTransport::new();
    let tls = client.0.config().tls_config();
    assert!(matches!(tls.root_certs(), RootCerts::PlatformVerifier));
    assert!(!tls.disable_verification());
}

#[test]
fn refuses_plain_http() {
    let request = HttpRequest { url: "http://localhost/sheet-macos.json".into(), headers: vec![], timeout: None };
    assert!(matches!(ReleaseTransport::new().get(&request), Err(TransportError::RedirectRefused(_))));
}

#[derive(Debug)]
struct ReleaseHosts(SocketAddr);

impl Resolver for ReleaseHosts {
    fn resolve(&self, uri: &Uri, _: &Config, _: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        let mut addresses = self.empty();
        match uri.host() {
            Some("proxy.test") => {}
            Some("assets.test") => addresses.push(([127, 0, 0, 1], 0).into()),
            _ => panic!("unexpected direct lookup of {uri}"),
        }
        addresses.push(self.0);
        Ok(addresses)
    }
}

fn request_lines(stream: &TcpStream) -> Vec<String> {
    BufReader::new(stream).lines().map(|line| line.expect("header")).take_while(|line| !line.is_empty()).collect()
}

#[test]
fn uses_the_proxy_then_honors_no_proxy_and_address_fallback_on_redirect() {
    let server = TcpListener::bind(("127.0.0.1", 0)).expect("local release server");
    let address = server.local_addr().expect("bound address");
    let worker = std::thread::spawn(move || {
        let (mut proxy, _) = server.accept().expect("proxy connection");
        assert_eq!(request_lines(&proxy)[0], "CONNECT release.test:80 HTTP/1.1");
        write!(proxy, "HTTP/1.1 200 Connection established\r\n\r\n").expect("tunnel");
        assert_eq!(request_lines(&proxy)[0], "GET /latest/download/sheet-macos.json HTTP/1.1");
        write!(proxy, "HTTP/1.1 302 Found\r\nLocation: http://assets.test/manifest\r\nContent-Length: 0\r\n\r\n")
            .expect("redirect");
        let (mut direct, _) = server.accept().expect("direct connection");
        let headers = request_lines(&direct);
        assert_eq!(headers[0], "GET /manifest HTTP/1.1");
        assert!(headers.iter().any(|line| line.eq_ignore_ascii_case("If-None-Match: \"old\"")));
        write!(direct, "HTTP/1.1 200 OK\r\nETag: \"next\"\r\nContent-Length: 5\r\n\r\n1.0.3").expect("manifest");
    });
    let proxy = Proxy::builder(ProxyProtocol::Http).host("proxy.test").no_proxy("assets.test").build().expect("proxy");
    let config = ReleaseTransport::client().https_only(false).proxy(Some(proxy)).build();
    let agent = Agent::with_parts(config, DefaultConnector::new(), ReleaseHosts(address));
    let mut response = ReleaseTransport(agent)
        .get(&HttpRequest {
            url: "http://release.test/latest/download/sheet-macos.json".into(),
            headers: vec![("If-None-Match".into(), "\"old\"".into())],
            timeout: Some(Duration::from_secs(5)),
        })
        .expect("manifest");
    assert_eq!(response.status, 200);
    assert_eq!(response.header("etag"), Some("\"next\""));
    let mut body = String::new();
    response.body.read_to_string(&mut body).expect("body");
    assert_eq!(body, "1.0.3");
    worker.join().expect("release server");
}

#[test]
fn limits_header_wait_without_cutting_off_a_slow_archive() {
    let server = TcpListener::bind(("127.0.0.1", 0)).expect("local archive server");
    let request = HttpRequest {
        url: format!("http://{}/archive", server.local_addr().expect("address")),
        headers: vec![],
        timeout: Some(Duration::from_secs(3)),
    };
    assert_eq!(ReleaseTransport::new().0.config().timeouts().recv_response, Some(Duration::from_secs(60)));
    let limit = Duration::from_millis(200);
    let client = ReleaseTransport::client().https_only(false).proxy(None).timeout_recv_response(Some(limit)).build();
    let transport = ReleaseTransport(client.into());
    // Leave the first connection queued so TCP succeeds but no headers arrive.
    assert!(matches!(transport.get(&request), Err(TransportError::Network(reason)) if reason.contains("receive response")));
    drop(server.accept().expect("stalled connection"));

    let worker = std::thread::spawn(move || {
        let (mut stream, _) = server.accept().expect("archive connection");
        request_lines(&stream);
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n").expect("headers");
        std::thread::sleep(limit * 2);
        stream.write_all(b"data").expect("archive");
    });
    let mut response = transport.get(&request).expect("archive response");
    let mut body = Vec::new();
    response.body.read_to_end(&mut body).expect("archive body");
    assert_eq!(body, b"data");
    worker.join().expect("archive server");
}
