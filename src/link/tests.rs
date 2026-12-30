use super::net::{Event, Identity, Net, builder, new_key};
use super::wire::{Message, State, code, commitment, show_code, unhex};
use crate::api::subsonic::hex;
use serde_json::Value;
use std::time::Duration;

fn cases() -> Value {
    serde_json::from_str(include_str!("../../tests/fixtures/link.json")).unwrap()
}

fn bytes(value: &Value) -> Vec<u8> {
    unhex(value.as_str().unwrap()).unwrap()
}

#[test]
fn the_handshake_and_the_frames_match_the_vectors() {
    let cases = &cases()["handshake"];
    let (statics, ephemerals) = (["initiatorStatic", "responderStatic"].map(|key| bytes(&cases[key])), ["initiatorEphemeral", "responderEphemeral"].map(|key| bytes(&cases[key])));
    let mut caller = builder().local_private_key(&statics[0]).unwrap().fixed_ephemeral_key_for_testing_only(&ephemerals[0]).build_initiator().unwrap();
    let mut called = builder().local_private_key(&statics[1]).unwrap().fixed_ephemeral_key_for_testing_only(&ephemerals[1]).build_responder().unwrap();
    let (mut out, mut payload) = ([0; 256], [0; 256]);
    for (index, message) in cases["messages"].as_array().unwrap().iter().enumerate() {
        let (from, to) = if index % 2 == 0 { (&mut caller, &mut called) } else { (&mut called, &mut caller) };
        let length = from.write_message(&[], &mut out).unwrap();
        assert_eq!(hex(&out[..length]), message.as_str().unwrap(), "message {index}");
        to.read_message(&out[..length], &mut payload).unwrap();
    }
    assert_eq!(hex(caller.get_handshake_hash()), cases["hash"].as_str().unwrap());
    assert_eq!(hex(caller.get_remote_static().unwrap()), cases["responderPublic"].as_str().unwrap());
    let (mut caller, mut called) = (caller.into_transport_mode().unwrap(), called.into_transport_mode().unwrap());
    for frame in cases["frames"].as_array().unwrap() {
        let (from, to) = if frame["from"] == "initiator" { (&mut caller, &mut called) } else { (&mut called, &mut caller) };
        let plain = [&[1], frame["plain"].as_str().unwrap().as_bytes()].concat();
        let length = from.write_message(&plain, &mut out).unwrap();
        assert_eq!(hex(&out[..length]), frame["sealed"].as_str().unwrap());
        let length = to.read_message(&out[..length], &mut payload).unwrap();
        assert_eq!(payload[..length], plain);
    }
}

#[test]
fn both_screens_show_the_number_of_the_vectors() {
    let all = cases();
    let (first, second) = (bytes(&all["pairing"]["first"]), bytes(&all["pairing"]["second"]));
    assert_eq!(hex(&commitment(&first)), all["pairing"]["commitment"].as_str().unwrap());
    assert_eq!(show_code(code(&bytes(&all["handshake"]["hash"]), &first, &second)), all["pairing"]["code"].as_str().unwrap());
    assert_eq!((unhex("0g"), unhex("abc"), unhex("ñ")), (None, None, None));
}

#[test]
fn messages_read_and_write_as_agreed() {
    let all = cases();
    for case in all["messages"].as_array().unwrap() {
        let message: Message = serde_json::from_value(case.clone()).unwrap();
        assert_ne!(message, Message::Unknown, "{case}");
        assert_eq!(serde_json::to_value(&message).unwrap(), *case);
    }
    let tolerated: Vec<Message> = all["tolerated"].as_array().unwrap().iter().map(|case| serde_json::from_value(case.clone()).unwrap()).collect();
    assert_eq!(tolerated[..2], [Message::Unknown, Message::Pause]);
    assert_eq!(tolerated[3], Message::State(State { playing: true, ..State::default() }));
}

async fn wait(events: &async_channel::Receiver<Event>, wanted: impl Fn(&Event) -> bool) -> Event {
    let search = async {
        loop {
            let event = events.recv().await.unwrap();
            if wanted(&event) {
                return event;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), search).await.expect("the event in time")
}

#[test]
fn two_devices_talk_and_notice_when_the_other_leaves() {
    let identity = |id: &str| Identity { key: new_key(), id: id.into(), name: id.into(), run: String::new() };
    let ((sender_a, a), (sender_b, b)) = (async_channel::unbounded(), async_channel::unbounded());
    let (caller, called) = (Net::start_on(identity("aaaaaa"), sender_a, Some(0)), Net::start_on(identity("bbbbbb"), sender_b, Some(0)));
    let address = std::net::SocketAddr::from(([127, 0, 0, 1], called.port().unwrap()));
    caller.dial("bbbbbb".into(), vec![address]);
    crate::core::RUNTIME.block_on(async {
        let Event::Open { conn: here, handshake: one, dialed: Some(dialed), .. } = wait(&a, |event| matches!(event, Event::Open { .. })).await else { panic!() };
        let Event::Open { conn: there, handshake: other, dialed: None, .. } = wait(&b, |event| matches!(event, Event::Open { .. })).await else { panic!() };
        assert_eq!((one, dialed), (other, "bbbbbb".into()));
        // More than one frame.
        let long = Message::PairNonce { nonce: "x".repeat(100_000) };
        caller.send(here, long.clone());
        called.send(there, Message::Ping);
        assert!(matches!(wait(&b, |event| matches!(event, Event::Received(..))).await, Event::Received(_, message) if message == long));
        assert!(matches!(wait(&a, |event| matches!(event, Event::Received(..))).await, Event::Received(_, Message::Ping)));
        // What was said before closing still arrives.
        called.send(there, Message::Bye);
        called.close(there);
        assert!(matches!(wait(&a, |event| matches!(event, Event::Received(..))).await, Event::Received(_, Message::Bye)));
        wait(&a, |event| matches!(event, Event::Closed(_))).await;
        wait(&b, |event| matches!(event, Event::Closed(_))).await;
    });
    drop(called);
    caller.dial("bbbbbb".into(), vec![address]);
    crate::core::RUNTIME.block_on(async { wait(&a, |event| matches!(event, Event::Unreachable { .. })).await });
}

#[test]
fn someone_who_does_not_speak_the_protocol_is_ignored() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (sender, events) = async_channel::unbounded();
    let net = Net::start_on(Identity { key: new_key(), id: "aaaaaa".into(), name: String::new(), run: String::new() }, sender, Some(0));
    let port = net.port().unwrap();
    crate::core::RUNTIME.block_on(async {
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(b"GET / HTTP/1.1\r\nHost: dromedary\r\n\r\n").await.unwrap();
        stream.shutdown().await.unwrap();
        let mut answer = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer)).await.expect("it hangs up");
        assert!(answer.is_empty());
    });
    assert!(events.is_empty());
}
