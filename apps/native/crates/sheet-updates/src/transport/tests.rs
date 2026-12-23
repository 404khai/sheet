use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use super::*;

#[test]
fn refuses_plain_http() {
    let request = HttpRequest { url: "http://localhost/sheet-macos.json".into(), headers: vec![], timeout: None };
    assert!(matches!(ReleaseTransport::new().get(&request), Err(TransportError::RedirectRefused(_))));
}

#[test]
fn follows_the_release_redirect_past_an_unreachable_address() {
    let server = TcpListener::bind(("127.0.0.1", 0)).expect("local release server");
    let address = server.local_addr().expect("bound address");
    let worker = std::thread::spawn(move || {
        for reply in [
            "302 Found\r\nLocation: http://assets.test/manifest\r\nContent-Length: 0\r\n\r\n",
            "200 OK\r\nETag: \"next\"\r\nContent-Length: 5\r\n\r\n1.0.3",
        ] {
            let (mut stream, _) = server.accept().expect("request");
            let mut headers =
                BufReader::new(&stream).lines().map(|line| line.expect("header")).take_while(|line| !line.is_empty());
            assert!(headers.any(|line| line.eq_ignore_ascii_case("If-None-Match: \"old\"")));
            write!(stream, "HTTP/1.1 {reply}").expect("response");
        }
    });
    let agent = ReleaseTransport::client()
        .https_only(false)
        .try_proxy_from_env(false)
        .resolver(move |host: &str| match host {
            "release.test:80" => Ok(vec![address]),
            "assets.test:80" => Ok(vec![([127, 0, 0, 1], 0).into(), address]),
            _ => panic!("unexpected host {host}"),
        })
        .build();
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
