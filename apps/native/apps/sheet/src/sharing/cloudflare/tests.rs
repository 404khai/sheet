use super::*;
use serde_json::json;

#[test]
fn accepts_only_authenticated_profiles_for_the_selected_cli() {
    let mut data = json!({"authenticated":true,"tokenValid":true,"accounts":[
        {"id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","name":"Team"}
    ]});
    let rows = accounts(Cli::Cf, &data).ok().expect("cf profile");
    assert_eq!(rows[0].name, "Team");
    assert!(accounts(Cli::Wrangler, &data).is_err());
    data["tokenValid"] = json!(false);
    assert!(accounts(Cli::Cf, &data).is_err());
    data["loggedIn"] = json!(true);
    assert!(accounts(Cli::Wrangler, &data).is_ok());
    data["accounts"][0]["id"] = json!("../invalid");
    assert!(accounts(Cli::Wrangler, &data).is_err());
}

#[test]
fn running_tunnels_are_distinct_from_idle_connectors() {
    let mut value = json!({"id":"01234567-1234-1234-1234-abcdef012345","name":"Sheet","status":"healthy","config_src":"cloudflare"});
    assert!(tunnel(&value).expect("running").running);
    value["status"] = json!("down");
    assert!(!tunnel(&value).expect("idle").running);
    value["config_src"] = json!("local");
    assert!(tunnel(&value).is_none());
    value["remote_config"] = json!(true);
    value["deleted_at"] = json!("2026-10-02");
    assert!(tunnel(&value).is_none());
}

#[test]
fn only_dedicated_public_http_routes_can_serve_a_viewer() {
    let mut config = json!({"config":{"ingress":[
        {"hostname":"share.example.org","service":"http://localhost:44107"},
        {"service":"http_status:404"}
    ]}});
    assert_eq!(route(&config).expect("valid").port, 44107);
    for service in ["http://localhost:4100", "http://localhost:4101", "http://192.168.0.1:8000", "ssh://localhost:2200", "http://localhost:0", "http://localhost:5555/path"] {
        config["config"]["ingress"][0]["service"] = json!(service);
        assert!(route(&config).is_none());
    }
    config["config"]["ingress"][0]["service"] = json!("http://127.0.0.1:44107");
    for host in ["*.example.org", "localhost", "127.0.0.1", "a.example.org/path", "a.example.org#secret"] {
        config["config"]["ingress"][0]["hostname"] = json!(host);
        assert!(route(&config).is_none());
    }
    config["config"]["ingress"][0]["hostname"] = json!("share.example.org");
    config["config"]["ingress"][0]["path"] = json!("/admin");
    assert!(route(&config).is_none());
    config["config"]["ingress"][0]["path"] = Value::Null;
    config["config"]["ingress"][1]["service"] = json!("http://localhost:4100");
    assert!(route(&config).is_none());
}
