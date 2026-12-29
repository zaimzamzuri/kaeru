//! Finds the user's other computers in the network. A question goes to everybody there, and Kaeru answers with its port and a
//! mark. Nobody is trusted because of an answer: that takes the key.

use crate::is_near;
use if_addrs::{IfAddr, get_if_addrs};
use serde::{Deserialize, Serialize};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

const QUESTION: &[u8; 5] = b"kae1?";
const ANSWER: &[u8; 5] = b"kae1!";
/// A question is longer than its answer. So nobody can use this computer to send somebody else more than they send themselves.
const SIZE: usize = 256;
/// The question has a number, and an answer to another question does not count.
const NUMBER: usize = 8;
/// More networks than this no computer at home has, not even with virtual ones.
const NETWORKS: usize = 16;

/// What a computer says about itself to everybody in the network. Its name is not among it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sign {
    pub port: u16,
    /// See `Key::mark`.
    pub mark: String,
    /// It shows a code right now.
    pub open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub at: SocketAddr,
    pub mark: String,
    pub open: bool,
}

/// Answers one question, if one comes before the socket's patience ends.
pub fn answer(socket: &UdpSocket, sign: &Sign) -> io::Result<()> {
    let mut question = [0; SIZE + 1];
    let (size, from) = socket.recv_from(&mut question)?;
    if size != SIZE || !question.starts_with(QUESTION) || !is_near(from.ip()) {
        return Ok(());
    }
    let number = &question[QUESTION.len()..QUESTION.len() + NUMBER];
    let out = [&ANSWER[..], number, &serde_json::to_vec(sign)?].concat();
    if out.len() <= SIZE {
        socket.send_to(&out, from)?;
    }
    Ok(())
}

/// Where to call: from each address of this computer into the network that belongs to it.
pub fn everywhere(port: u16) -> Vec<(Ipv4Addr, SocketAddr)> {
    let all = get_if_addrs().unwrap_or_default().into_iter().filter_map(|i| match i.addr {
        // A tunnel to a single computer has nobody else in it.
        IfAddr::V4(a) if !a.ip.is_loopback() && a.prefixlen < 31 => Some((a.ip, a.broadcast?)),
        _ => None,
    });
    all.filter(|(ip, _)| is_near((*ip).into())).take(NETWORKS).map(|(ip, all)| (ip, (all, port).into())).collect()
}

/// Where the user's other computers can reach this one.
pub fn addresses() -> Vec<Ipv4Addr> {
    // Nothing is sent by this. The system only finds out which way a message would take.
    let usual = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).and_then(|s| {
        s.connect((Ipv4Addr::new(192, 0, 2, 1), crate::PORT))?;
        s.local_addr()
    });
    let usual = usual.ok().map(|at| at.ip());
    let all = get_if_addrs().unwrap_or_default().into_iter().filter_map(|i| match i.addr {
        IfAddr::V4(a) if !a.ip.is_loopback() && !a.ip.is_link_local() && is_near(a.ip.into()) => Some(a.ip),
        _ => None,
    });
    let mut all: Vec<Ipv4Addr> = all.collect();
    all.sort_by_key(|ip| usual != Some((*ip).into()));
    all
}

/// Everybody who answers within `wait`, each once.
pub fn look(places: &[(Ipv4Addr, SocketAddr)], wait: Duration) -> Vec<Found> {
    let mut found: Vec<Found> = Vec::new();
    std::thread::scope(|s| {
        let asked: Vec<_> = places.iter().map(|(from, to)| s.spawn(move || ask(*from, *to, wait))).collect();
        for some in asked {
            for one in some.join().ok().and_then(Result::ok).unwrap_or_default() {
                if !found.iter().any(|f| f.mark == one.mark) {
                    found.push(one);
                }
            }
        }
    });
    found
}

fn ask(from: Ipv4Addr, to: SocketAddr, wait: Duration) -> io::Result<Vec<Found>> {
    let socket = UdpSocket::bind((from, 0))?;
    socket.set_broadcast(true)?;
    socket.set_read_timeout(Some(Duration::from_millis(100)))?;
    let number = platform::random(NUMBER);
    let mut question = vec![0; SIZE];
    question[..QUESTION.len()].copy_from_slice(QUESTION);
    question[QUESTION.len()..QUESTION.len() + NUMBER].copy_from_slice(&number);
    let expected = [&ANSWER[..], &number].concat();
    let (began, mut again) = (Instant::now(), Duration::ZERO);
    let (mut found, mut answer) = (Vec::new(), [0; SIZE]);
    while began.elapsed() < wait {
        // Messages of this kind may get lost, above all over a wireless network. So it is asked more than once.
        if began.elapsed() >= again {
            let _ = socket.send_to(&question, to);
            again = began.elapsed() + Duration::from_millis(300);
        }
        let Ok((size, from)) = socket.recv_from(&mut answer) else { continue };
        let Some(inside) = answer[..size].strip_prefix(&expected[..]).filter(|_| is_near(from.ip())) else { continue };
        if let Ok(sign) = serde_json::from_slice::<Sign>(inside)
            && sign.mark.len() == 16
        {
            let one = Found { at: SocketAddr::new(from.ip(), sign.port), mark: sign.mark, open: sign.open };
            if !found.contains(&one) && found.len() < 200 {
                found.push(one);
            }
        }
    }
    Ok(found)
}

#[test]
fn an_answer_to_the_right_question() {
    let here = Ipv4Addr::LOCALHOST;
    let socket = UdpSocket::bind((here, 0)).unwrap();
    socket.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    let at = socket.local_addr().unwrap();
    let sign = Sign { port: 4711, mark: "0123456789abcdef".into(), open: true };
    let end = Instant::now() + Duration::from_millis(500);
    let answers = std::thread::spawn({
        let sign = sign.clone();
        move || {
            while Instant::now() < end {
                let _ = answer(&socket, &sign);
            }
        }
    });
    // A question that is too short gets no answer.
    let short = UdpSocket::bind((here, 0)).unwrap();
    short.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    short.send_to(QUESTION, at).unwrap();
    assert!(short.recv_from(&mut [0; SIZE]).is_err());
    let found = look(&[(here, at)], Duration::from_millis(250));
    assert_eq!(found, [Found { at: (here, 4711).into(), mark: sign.mark, open: true }]);
    answers.join().unwrap();
}
