use botd_client::{Client, ConnectError, ConnectOptions, Credentials, Route};
use botd_protocol::{
    ClientFrame, DeviceRole,
    codec::{self, Decoded},
    pairing::Fingerprint,
};
use std::path::PathBuf;

// Build as a temporary example against the pinned client TLS implementation.
mod credentials {
    pub use botd_client::Credential;
}
#[allow(dead_code)]
#[path = "../src/tcp.rs"]
mod tcp;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    std::panic::set_hook(Box::new(|_| eprintln!("loopback route failed")));
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    assert_eq!(home.parent(), Some(std::path::Path::new("/var/tmp")));
    assert!(
        home.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("pulse-qual-")
    );
    let target = std::env::var("LAB_ENDPOINT").unwrap();
    assert!(
        target
            .parse::<std::net::SocketAddr>()
            .unwrap()
            .ip()
            .is_loopback()
    );
    let vault = Credentials::new(home.join("device.toml"));
    if std::env::args().nth(1).as_deref() == Some("enroll") {
        let op = Client::connect(ConnectOptions {
            routes: vec![Route::Socket(home.join("RUNTIME_DIR/botd/server.sock"))],
            autostart: None,
            name: "lab".into(),
        })
        .await
        .unwrap();
        let code = op
            .create_pairing_code(Some(DeviceRole::Operator), Some("review-lab".into()))
            .await
            .unwrap();
        let pin = Fingerprint::parse(&code.fingerprint).unwrap();
        let paired = botd_client::pair(
            &target,
            &code.code,
            Some(pin),
            Some("review-lab"),
            "local review",
        )
        .await
        .unwrap();
        vault.store("lab", &paired.credential).unwrap();
        println!("{}", paired.credential.device);
        return;
    }
    assert!(std::env::args().skip(1).eq(["--host", "lab"]));
    let cred = vault.get("lab").unwrap().unwrap();
    let (mut io, _) = tcp::connect(&target, Some(cred.fingerprint)).await.unwrap();
    let mut input = tokio::io::stdin();
    let Some(Decoded::Frame(ClientFrame::Hello(mut h))) =
        codec::read::<ClientFrame>(&mut input).await.unwrap()
    else {
        return;
    };
    assert!(h.token.is_none() && h.pair.is_none());
    h.token = Some(cred.token);
    codec::write(&mut io, &ClientFrame::Hello(h)).await.unwrap();
    let (mut rd, mut wr) = tokio::io::split(io);
    // Drain and flush the received Wire frame before following TCP EOF.
    use std::io::Write;
    use tokio::io::AsyncReadExt;
    let recv = async {
        let mut output = std::io::stdout().lock();
        while let Ok(n) = rd.read_u32().await {
            assert!(n > 0 && n <= botd_protocol::MAX_FRAME);
            let mut frame = vec![0; n as usize];
            rd.read_exact(&mut frame).await.unwrap();
            // Pulse may reap this process as soon as the denial reaches stdout.
            let v: serde_json::Value = serde_json::from_slice(&frame).unwrap();
            if v["type"] == "error" && v["code"] == "unauthenticated" {
                let mut denials = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(home.join("denials"))
                    .unwrap();
                writeln!(denials, "unauthenticated").unwrap();
            }
            output.write_all(&n.to_be_bytes()).unwrap();
            output.write_all(&frame).unwrap();
            output.flush().unwrap();
        }
    };
    tokio::select! {
        _ = recv => {},
        _ = tokio::io::copy(&mut input, &mut wr) => {},
    }
    // A blocked stdin read can otherwise keep the runtime alive after TLS EOF.
    std::process::exit(0)
}
