use super::*;
use appliance_sdk::{
    AccountRole, AccountSpec, IdentitySpec,
    observe::{Record, Severity},
};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::{
        linux::net::SocketAddrExt,
        unix::net::{SocketAddr, UnixListener, UnixStream},
    },
};

fn installed_fixture() -> io::Result<installed_boot_runtime::Runtime> {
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
    Ok(installed_boot_runtime::Runtime::for_control_test(handoff))
}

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
        &appliance_sdk::ServiceConfig::default(),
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

    let mut installed = installed_fixture()?;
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

#[test]
fn configured_mutation_modes_apply_to_real_peer_requests() -> io::Result<()> {
    use appliance_sdk::{ServiceConfig, ServiceSpec};

    let uid = unsafe { libc::geteuid() };
    let endpoint = format!(
        "appliance-init-policy-mutations-test-{}",
        std::process::id()
    );
    let address = SocketAddr::from_abstract_name(endpoint)?;
    let server = UnixListener::bind_addr(&address)?;
    server.set_nonblocking(true)?;

    let temp = std::env::temp_dir().join(format!(
        "appliance-policy-state-{}",
        fs::read_to_string("/proc/sys/kernel/random/uuid")?.trim()
    ));
    fs::create_dir(&temp)?;
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(temp.clone());

    let worker = ServiceSpec::restart("worker", "/usr/bin/worker").user(1200, 1200);
    let config = ServiceConfig::new([worker.clone()]);
    let identity = |role| {
        let mut identity = IdentitySpec::new("Test OS", "1", "test");
        if uid != 0 {
            identity.accounts.retain(|account| account.uid != uid);
            identity
                .accounts
                .push(AccountSpec::new("operator", uid, 1200, role));
        }
        identity
    };
    let make_access = |role, policy: &[u8]| {
        let mut access = access::Access::for_control_test(identity(role), policy, &config);
        if uid != 0 {
            access.enroll_for_control_test("operator", temp.join("shadow"));
        }
        Some(access)
    };
    let mut access = make_access(
        AccountRole::Administrator,
        br#"{"version":2,"mutation-mode":"read-only","subjects":[]}"#,
    );
    let mut services = vec![Service::from_spec(&worker)];
    let mut journal = journal::Journal::default();
    let lifecycle = guest_lifecycle_runtime::Lifecycle::boot(false, false, &mut journal);

    let send = |frame: &[u8]| -> io::Result<UnixStream> {
        let mut client = UnixStream::connect_addr(&address)?;
        client.set_read_timeout(Some(Duration::from_secs(2)))?;
        client.write_all(frame)?;
        client.shutdown(Shutdown::Write)?;
        Ok(client)
    };
    let receive = |client: UnixStream,
                   services: &mut [Service],
                   access: &mut Option<access::Access>,
                   journal: &mut journal::Journal,
                   installed: Option<&mut installed_boot_runtime::Runtime>|
     -> io::Result<String> {
        process_service_control(&server, services, access, journal, &lifecycle, installed);
        let mut reply = String::new();
        BufReader::new(client).read_line(&mut reply)?;
        Ok(reply)
    };
    macro_rules! request {
        ($frame:expr) => {
            receive(
                send($frame)?,
                &mut services,
                &mut access,
                &mut journal,
                None,
            )?
        };
    }

    assert!(request!(b"status worker\n").starts_with("OK worker 0 "));
    for frame in [
        &b"restart worker\n"[..],
        b"stop worker\n",
        b"start worker\n",
        b"restart network\n",
        b"v1 account lock operator\n",
        b"v1 account unlock operator\n",
        b"v1 poweroff\n",
        b"v1 lifecycle retry init-db\n",
        b"v1 update stage release\n",
        b"v1 update arm\n",
        b"v1 update discard\n",
    ] {
        assert_eq!(request!(frame), "ERR access denied\n", "{frame:?}");
    }
    assert!(services[0].enabled());
    assert!(!network_reload_allowed(access.as_ref()));
    if uid != 0 {
        assert_eq!(
            request!(appliance_sdk::access::PASSWORD_HEADER),
            "ERR incomplete password request\n"
        );
    }

    access = make_access(
        AccountRole::Administrator,
        br#"{"version":2,"mutation-mode":"admin-only","subjects":[]}"#,
    );
    assert_eq!(request!(b"stop worker\n"), "OK accepted\n");
    assert!(!services[0].enabled());
    assert!(network_reload_allowed(access.as_ref()));

    if uid == 0 {
        // Root exercises the built-in mode checks above. Delegation needs a non-root peer.
        return Ok(());
    }
    access = make_access(
        AccountRole::Login,
        br#"{"version":2,"mutation-mode":"admin-only","subjects":[]}"#,
    );
    assert_eq!(request!(b"restart worker\n"), "ERR access denied\n");

    let policy = format!(
        r#"{{"version":2,"mutation-mode":"custom","subjects":[{{
            "account":"operator","uid":{uid},"grants":[
                {{"operation":"service-status","service":"worker"}},
                {{"operation":"service-control","action":"restart","service":"worker"}}
            ]
        }}]}}"#
    );
    access = make_access(AccountRole::Login, policy.as_bytes());
    assert!(request!(b"status worker\n").starts_with("OK worker 0 "));
    for frame in [
        &b"start worker\n"[..],
        b"stop worker\n",
        b"restart other\n",
        b"restart network\n",
        b"restart @guest-exec\n",
        b"restart console\n",
        b"v1 account unlock operator\n",
        b"v1 poweroff\n",
        b"v1 update stage release\n",
        b"v1 lifecycle retry init-db\n",
    ] {
        assert_eq!(request!(frame), "ERR access denied\n", "{frame:?}");
    }
    for frame in [
        &b"restart worker --arg\n"[..],
        b"v1 policy set\n",
        b"v1 exec /bin/sh\n",
        b"v1 whoami 0\n",
    ] {
        assert_eq!(request!(frame), "ERR unknown or malformed operation\n");
    }
    assert_eq!(
        request!(b"restart worker\nrestart worker\n"),
        "ERR extra data after request\n"
    );
    assert!(!services[0].enabled());

    services[0].args.push("drift".into());
    assert_eq!(request!(b"restart worker\n"), "ERR access denied\n");
    services[0].args.clear();
    let dependent = ServiceSpec::restart("console", "/unused").after("worker");
    services.push(Service::from_spec(&dependent));
    assert_eq!(request!(b"restart worker\n"), "ERR access denied\n");
    services.pop();
    assert!(!services[0].enabled());
    let mut installed = installed_fixture()?;
    assert_eq!(
        receive(
            send(b"restart worker\n")?,
            &mut services,
            &mut access,
            &mut journal,
            Some(&mut installed)
        )?,
        "ERR access denied\n"
    );
    assert!(!services[0].enabled());
    assert_eq!(request!(b"restart worker\n"), "OK accepted\n");
    assert!(services[0].enabled());
    let queued = send(b"restart worker\n")?;
    access.as_mut().unwrap().set_locked("operator", true)?;
    assert_eq!(
        receive(queued, &mut services, &mut access, &mut journal, None)?,
        "ERR access denied\n"
    );
    assert_eq!(request!(b"restart worker\n"), "ERR access denied\n");
    Ok(())
}
