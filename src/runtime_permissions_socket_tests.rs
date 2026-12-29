use super::*;
use appliance_sdk::{
    AccountRole, AccountSpec, IdentitySpec,
    observe::{Record, Severity},
};
use std::{
    io::{self, Read, Write},
    net::Shutdown,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
};

#[test]
fn existing_control_socket_dispatches_the_kernel_peers_scoped_requests() -> io::Result<()> {
    let endpoint = format!("appliance-init-policy-test-{}", std::process::id());
    let address = SocketAddr::from_abstract_name(endpoint)?;
    let server = UnixListener::bind_addr(&address)?;
    server.set_nonblocking(true)?;

    let uid = unsafe { libc::geteuid() };
    let mut identity = IdentitySpec::new("Test OS", "1", "test");
    identity.accounts.retain(|account| account.uid != uid);
    let grants = if uid == 0 {
        "[]".into()
    } else {
        identity
            .accounts
            .push(AccountSpec::new("reader", uid, uid, AccountRole::Service));
        format!(
            r#"[{{"account":"reader","uid":{uid},"grants":[
                {{"operation":"service-status","service":"worker"}},
                {{"operation":"journal","service":"worker"}}
            ]}}]"#
        )
    };
    let policy = format!(r#"{{"version":1,"subjects":{grants}}}"#);
    let mut access = Some(access::Access::for_control_test(
        identity,
        policy.as_bytes(),
    ));
    let mut services = ["worker", "other"].map(|name| {
        Service::new(
            name,
            "/unused",
            Vec::new(),
            ServicePolicy::Restart,
            ServiceOptions::default(),
        )
    });
    let mut journal = journal::Journal::default();
    let lifecycle = guest_lifecycle_runtime::Lifecycle::boot(false, false, &mut journal);
    journal.event(Some("worker"), Severity::Info, "permitted journal record");
    journal.event(Some("other"), Severity::Info, "unrelated journal record");

    let product = serde_json::json!({"id": "test", "channel": "stable", "arch": "x86_64"});
    let handoff = serde_json::from_value(serde_json::json!({
        "installation": {
            "policy": {"product": product, "boot_abi": 1, "max_image_bytes": 1, "keys": []},
            "system_device": "/dev/testsystem",
            "data_device": "/dev/testdata",
            "data_schema": 1,
            "required_services": ["worker"],
        },
        "slot": "B",
        "trial": {
            "slot": "B",
            "release": {"sequence": 2, "system": "1.0.0", "application": "1.0.0"},
            "product": product,
            "attempt": vec![0_u8; 32],
        },
        "watchdog": null,
    }))?;
    let mut installed = installed_boot_runtime::Runtime::for_control_test(handoff);
    let mut request = |line: &str| -> io::Result<String> {
        let mut client = UnixStream::connect_addr(&address)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        client.write_all(line.as_bytes())?;
        client.shutdown(Shutdown::Write)?;
        process_service_control(
            &server,
            &mut services,
            &mut access,
            &mut journal,
            &lifecycle,
            Some(&mut installed),
        );
        let mut reply = String::new();
        client.read_to_string(&mut reply)?;
        Ok(reply)
    };

    let name = if uid == 0 { "root" } else { "reader" };
    assert_eq!(request("v1 whoami\n")?, format!("OK v1 {uid} {name}\n"));
    assert!(request("status worker\n")?.starts_with("OK worker 0 "));
    let reply = request("v1 journal worker - - 10\n")?;
    assert!(reply.starts_with("OK v1 journal\n"));
    let records = reply
        .lines()
        .skip(1)
        .map(Record::decode)
        .collect::<io::Result<Vec<_>>>()?;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].service.as_deref(), Some("worker"));
    assert_eq!(records[0].message, "permitted journal record");
    assert_eq!(
        request("v2 whoami\n")?,
        "ERR unknown or malformed operation\n"
    );
    assert_eq!(
        request("v1 update stage release target\n")?,
        "ERR unknown or malformed operation\n"
    );
    assert_eq!(
        request("stop worker\nv1 whoami\n")?,
        "ERR extra data after request\n"
    );
    if uid == 0 {
        assert_eq!(request("stop worker\n")?, "OK accepted\n");
        let reply = request("v1 update status\n")?;
        let status: serde_json::Value =
            serde_json::from_str(reply.strip_prefix("OK v1 ").unwrap())?;
        assert_eq!(status["running_slot"], "B");
        assert_eq!(status["trial"], true);
        assert_eq!(status["busy"], false);
        for line in [
            "v1 update stage release\n",
            "v1 update arm\n",
            "v1 update discard\n",
        ] {
            assert!(
                request(line)?.ends_with("update changes require an idle known-good boot\n"),
                "{line}"
            );
        }
        assert!(!services[0].enabled());
    } else {
        for line in [
            "status other\n",
            "v1 journal ~ - - 10\n",
            "v1 journal other - - 10\n",
            "stop worker\n",
            "v1 lifecycle retry init-db\n",
            "v1 update status\n",
            "v1 update stage release\n",
            "v1 update arm\n",
            "v1 update discard\n",
        ] {
            assert_eq!(request(line)?, "ERR access denied\n", "{line}");
        }
        assert!(services[0].enabled());
    }
    Ok(())
}
