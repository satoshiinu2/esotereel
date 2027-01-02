use super::*;

fn parse(values: &[&str]) -> Result<ServerArgs, String> {
    parse_args(values.iter().map(|v| v.to_string()))
}

#[test]
fn parse_args_defaults_to_loopback_visitor() {
    let args = parse(&[]).unwrap();
    assert_eq!(args.addr, DEFAULT_SERVER_ADDR);
    assert!(!args.session_config.allow_remote_bind);
    assert_eq!(args.session_config.default_level, PermissionLevel::Visitor);
    assert!(args.session_config.local_token.is_none());
}

#[test]
fn parse_args_reads_session_options() {
    let args = parse(&[
        "--addr",
        "0.0.0.0:12345",
        "--allow-remote-bind",
        "--default-level",
        "member",
        "--upload-quota-bytes",
        "1024",
        "--local-token",
        "secret",
        "--plugin-dir",
        "plugins/std",
        "--working-dir",
        "work",
    ])
    .unwrap();
    assert_eq!(args.addr, "0.0.0.0:12345");
    assert!(args.session_config.allow_remote_bind);
    assert_eq!(args.session_config.default_level, PermissionLevel::Member);
    assert_eq!(args.session_config.upload_quota_bytes, 1024);
    assert_eq!(args.session_config.local_token.as_deref(), Some("secret"));
    assert_eq!(args.std_plugin_dir, Some(PathBuf::from("plugins/std")));
    assert_eq!(args.working_dir, Some(PathBuf::from("work")));
}

#[test]
fn parse_args_rejects_unknown_and_invalid() {
    assert!(parse(&["--nope"]).is_err());
    assert!(parse(&["--addr"]).is_err());
    assert!(parse(&["--default-level", "admin"]).is_err());
    assert!(parse(&["--upload-quota-bytes", "-1"]).is_err());
}
