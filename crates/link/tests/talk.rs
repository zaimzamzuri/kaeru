use link::{Client, Home, Server};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::broadcast;

/// The folder goes when the test is over.
fn home(name: &str) -> (Home, tempfile::TempDir) {
    let (user, dir) = (platform::user().unwrap(), tempfile::tempdir().unwrap());
    (
        Home {
            data: dir.path().into(),
            own: dir.path().into(),
            door: format!("kaeru-test-{user}-{}-{name}", std::process::id()),
        },
        dir,
    )
}

/// The bare door, without anybody who knows what to say.
#[cfg(windows)]
async fn knock(home: &Home) -> std::io::Result<impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> {
    tokio::net::windows::named_pipe::ClientOptions::new().open(format!(r"\\.\pipe\{}", home.door))
}
#[cfg(unix)]
async fn knock(home: &Home) -> std::io::Result<impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin> {
    tokio::net::UnixStream::connect(home.data.join("door")).await
}

fn serve(home: &Home) -> broadcast::Sender<Arc<str>> {
    let (events, _) = broadcast::channel(8);
    let call = |what: &str, args: &Value| match what {
        "double" => Ok(json!(args["n"].as_i64().unwrap() * 2)),
        "slow" => {
            std::thread::sleep(Duration::from_millis(300));
            Ok(json!("slow"))
        }
        "broken" => panic!("on purpose"),
        other => Err(format!("no {other}")),
    };
    tokio::spawn(Server::new(home).unwrap().serve(Arc::new(call), events.clone()));
    events
}

#[tokio::test]
async fn questions_answers_and_events() {
    let (home, _dir) = home("talk");
    assert!(Client::connect(&home).await.is_err());
    let events = serve(&home);
    assert!(Server::new(&home).is_err(), "a second one must not get the same door");
    let (one, mut hears) = Client::connect(&home).await.unwrap();
    let (two, mut deaf) = Client::connect(&home).await.unwrap();
    // A long answer does not hold up the short ones.
    let (slow, quick) = tokio::join!(one.call("slow", json!({})), async {
        let answer = one.call("double", json!({ "n": 21 })).await;
        (answer, two.call("double", json!({ "n": 1 })).await)
    });
    assert_eq!((slow, quick), (Ok(json!("slow")), (Ok(json!(42)), Ok(json!(2)))));
    assert_eq!(one.call("fly", json!({})).await, Err("no fly".into()));
    assert!(one.call("broken", json!({})).await.unwrap_err().contains("mistake"));
    // Only who listens hears.
    one.call("listen", json!({})).await.unwrap();
    let letters = "ü🐸\n".repeat(1_000);
    events.send(json!({ "event": "x", "text": letters }).to_string().into()).unwrap();
    assert_eq!(hears.recv().await.unwrap()["text"], letters);
    assert!(deaf.try_recv().is_err());
}

#[tokio::test]
async fn who_sends_nonsense_is_shown_out_and_the_others_do_not_notice() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (home, _dir) = home("nonsense");
    serve(&home);
    let (good, _hears) = Client::connect(&home).await.unwrap();
    for words in ["nonsense\n", "{\"id\":1,\"cmd\":", "[1,2]\n"] {
        let mut raw = loop {
            // Between two guests the door is taken for a moment.
            match knock(&home).await {
                Ok(raw) => break raw,
                Err(_) => tokio::time::sleep(Duration::from_millis(5)).await,
            }
        };
        raw.write_all(words.as_bytes()).await.unwrap();
        raw.shutdown().await.unwrap();
        let mut rest = Vec::new();
        let _ = tokio::time::timeout(Duration::from_millis(200), raw.read_to_end(&mut rest)).await;
        assert!(rest.is_empty() || String::from_utf8_lossy(&rest).contains("error"));
    }
    assert_eq!(good.call("double", json!({ "n": 4 })).await, Ok(json!(8)));
}

/// A service that was killed leaves its door behind. The next one takes it, but never that of one that still runs.
#[cfg(unix)]
#[tokio::test]
async fn a_door_that_was_left_behind() {
    use std::os::unix::fs::PermissionsExt;
    let (home, dir) = home("left");
    drop(std::os::unix::net::UnixListener::bind(dir.path().join("door")).unwrap());
    assert!(dir.path().join("door").exists() && Client::connect(&home).await.is_err());
    serve(&home);
    assert!(Server::new(&home).is_err());
    let (one, _) = Client::connect(&home).await.unwrap();
    assert_eq!(one.call("double", json!({ "n": 4 })).await, Ok(json!(8)));
    assert_eq!(dir.path().metadata().unwrap().permissions().mode() & 0o777, 0o700, "nobody else looks in");
    let far = Home { data: dir.path().join("x".repeat(90)), ..home };
    assert!(Server::new(&far).err().unwrap().to_string().contains("too long"));
}
